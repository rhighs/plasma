//! The local HTTP + SSE server over the kernel. Requests are routed through
//! `plasma_protocol::OPERATIONS`, so the paths and status codes the server
//! answers are the ones the client was built against.

mod aclp;
mod events;
mod flows;
mod login;
mod mcp;
mod mermaid;
mod skills;
mod stem;
mod view;

use std::collections::{HashMap, HashSet};
use std::convert::Infallible;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use plasma_kernel::{Admission, Attachment, Kernel, NewSession, Reply, Signal, Tail};
use plasma_protocol::{Method, OPERATIONS, OperationSpec, ResponseKind, USERNAME};
use plasma_provider::{Cell, Listed};
use plasma_store::Reader;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast, mpsc, watch};
use tokio_util::sync::CancellationToken;

pub use events::Translator;

const HEARTBEAT: Duration = Duration::from_secs(15);
const MAX_BODY: usize = 16 * 1024 * 1024;
const BACKLOG_PAGE: usize = 512;
const ATTACHMENT_CAP: u64 = 256 * 1024;

/// Protocol operations this build answers with 404. Every other operation
/// has a handler; a unit test keeps the two sets covering `OPERATIONS`.
const UNSUPPORTED: &[&str] = &[
    "session.fork",
    "session.generate",
    "session.revert.stage",
    "session.revert.clear",
    "experimental.session.export",
    "integration.command.connect",
    "integration.command.status",
];

#[derive(Debug, Clone)]
pub struct Opts {
    /// The location used when a request names none.
    pub dir: String,
    pub password: String,
    pub version: String,
    pub model: Option<String>,
    pub config: Option<PathBuf>,
    /// Where a custom provider's cell is installed.
    pub cells: PathBuf,
    pub oauth: plasma_provider::OAuth,
    /// The number of open event streams, for a caller that keeps serving
    /// while any client is attached.
    pub clients: watch::Sender<usize>,
}

type Body = BoxBody<Bytes, Infallible>;

struct App {
    k: Kernel,
    opts: Opts,
    /// Idle readers; each blocking read takes one or opens another.
    readers: Mutex<Vec<Reader>>,
    /// Blocking reads in flight, so readers stay under [`READERS`]. A permit
    /// goes with its read onto the blocking pool, so it outlives a request
    /// that was dropped.
    slots: Arc<Semaphore>,
    url: String,
    auth: String,
    login: Mutex<Option<login::Attempt>>,
}

const IDLE_READERS: usize = 4;

/// Readers the blocking reads hold at once; each holds a few file descriptors.
const READERS: usize = 8;

/// Accept errors, such as running out of file descriptors, are retried after
/// 10 ms, doubling to 1 s, so a burst neither spins nor floods the log.
const ACCEPT_WAIT: Duration = Duration::from_millis(10);
const ACCEPT_WAIT_MAX: Duration = Duration::from_secs(1);

fn accept_wait(prev: Option<Duration>) -> Duration {
    prev.map_or(ACCEPT_WAIT, |w| (w * 2).min(ACCEPT_WAIT_MAX))
}

/// Counts an open event stream until the stream is dropped.
struct Subscriber(watch::Sender<usize>);

impl Subscriber {
    fn new(tx: &watch::Sender<usize>) -> Self {
        tx.send_modify(|n| *n += 1);
        Self(tx.clone())
    }
}

impl Drop for Subscriber {
    fn drop(&mut self) {
        self.0.send_modify(|n| *n = n.saturating_sub(1));
    }
}

/// Serves until `stop` fires. The kernel stays owned by the caller.
const STEM_TICK: Duration = Duration::from_secs(15);

pub async fn serve(
    k: Kernel,
    listener: TcpListener,
    opts: Opts,
    stop: CancellationToken,
) -> Result<(), plasma_kernel::Error> {
    log::info!(target: "plasma_server::diagnostics", "{}", json!({"event": "server.start"}));
    let url = listener
        .local_addr()
        .map(|a| format!("http://{a}/"))
        .map_err(|e| plasma_kernel::Error::Store(e.into()))?;
    let app = Arc::new(App {
        auth: plasma_protocol::basic_authorization(USERNAME, &opts.password),
        k,
        opts,
        readers: Mutex::new(Vec::new()),
        slots: Arc::new(Semaphore::new(READERS)),
        url,
        login: Mutex::new(None),
    });
    let (k, d) = (app.k.clone(), app.opts.dir.clone());
    tokio::task::spawn_blocking(move || k.skills(Path::new(&d)));
    let (k, halt) = (app.k.clone(), stop.clone());
    tokio::spawn(async move {
        loop {
            tokio::select! {
                () = halt.cancelled() => return,
                () = tokio::time::sleep(STEM_TICK) => {}
            }
            let ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(0));
            k.stem_tick(ms).await;
        }
    });
    if let Some(every) = app.k.resources_interval() {
        let (k, halt) = (app.k.clone(), stop.clone());
        tokio::spawn(async move {
            loop {
                k.resources_tick().await;
                tokio::select! {
                    () = halt.cancelled() => return,
                    () = tokio::time::sleep(every) => {}
                }
            }
        });
    }
    let mut wait: Option<Duration> = None;
    let mut failures = 0u32;
    loop {
        let sock = tokio::select! {
            () = stop.cancelled() => {
                log::info!(target: "plasma_server::diagnostics", "{}", json!({"event": "server.stop"}));
                return Ok(());
            },
            r = listener.accept() => match r {
                Ok((sock, _)) => {
                    if failures > 0 {
                        log::info!(target: "plasma_server::diagnostics", "{}", json!({"event": "server.accept_recovered", "failures": failures}));
                        (wait, failures) = (None, 0);
                    }
                    sock
                }
                Err(e) => {
                    if failures == 0 {
                        log::warn!(target: "plasma_server::diagnostics", "{}", json!({"event": "server.accept_failed", "error": e.to_string()}));
                    }
                    failures += 1;
                    let next = accept_wait(wait);
                    wait = Some(next);
                    tokio::select! {
                        () = stop.cancelled() => {}
                        () = tokio::time::sleep(next) => {}
                    }
                    continue;
                },
            },
        };
        let app = Arc::clone(&app);
        let stop = stop.clone();
        tokio::spawn(async move {
            let kill = CancellationToken::new();
            let svc = hyper::service::service_fn({
                let kill = kill.clone();
                move |req| {
                    let app = Arc::clone(&app);
                    let kill = kill.clone();
                    async move { Ok::<_, Infallible>(dispatch(app, req, kill).await) }
                }
            });
            let conn = hyper::server::conn::http1::Builder::new()
                .serve_connection(TokioIo::new(sock), svc);
            tokio::select! {
                _ = conn => {}
                () = stop.cancelled() => {}
                () = kill.cancelled() => {}
            }
        });
    }
}

async fn dispatch(
    app: Arc<App>,
    req: Request<Incoming>,
    kill: CancellationToken,
) -> Response<Body> {
    let started = std::time::Instant::now();
    let mut operation = None;
    let response = dispatch_request(app, req, &mut operation, kill).await;
    log::debug!(target: "plasma_server::diagnostics", "{}", json!({"event": "request.finish", "operation": operation, "status": response.status().as_u16(), "elapsed_ms": started.elapsed().as_millis()}));
    response
}

async fn dispatch_request(
    app: Arc<App>,
    req: Request<Incoming>,
    operation: &mut Option<&'static str>,
    kill: CancellationToken,
) -> Response<Body> {
    let given = req
        .headers()
        .get(hyper::header::AUTHORIZATION)
        .map_or(&b""[..], |v| v.as_bytes());
    if !same(given, app.auth.as_bytes()) {
        log::debug!(target: "plasma_server::diagnostics", "{}", json!({"event": "request.unauthorized"}));
        return error(401, "missing or wrong credentials");
    }
    let path = req.uri().path().to_owned();
    let q = Query::parse(req.uri().query().unwrap_or(""));
    let Some((op, params)) = route(req.method(), &path) else {
        return error(404, &format!("no route for {} {path}", req.method()));
    };
    *operation = Some(op.id);
    log::debug!(target: "plasma_server::diagnostics", "{}", json!({"event": "request.start", "operation": op.id}));
    if op.response == ResponseKind::Sse {
        let after = q
            .get("after")
            .or_else(|| {
                req.headers()
                    .get("last-event-id")
                    .and_then(|v| v.to_str().ok())
            })
            .map(str::parse::<i64>);
        return match after {
            Some(Err(_)) => error(400, "after must be an integer cursor"),
            Some(Ok(a)) => events(app, Some(a), kill).await,
            None => events(app, None, kill).await,
        };
    }
    let declared = req
        .headers()
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<u64>().ok());
    if declared.is_some_and(|n| n > MAX_BODY as u64) {
        return error(413, "request body too large");
    }
    let body = match http_body_util::Limited::new(req.into_body(), MAX_BODY)
        .collect()
        .await
    {
        Ok(b) => b.to_bytes(),
        Err(e) if e.is::<http_body_util::LengthLimitError>() => {
            return error(413, "request body too large");
        }
        Err(_) => return error(400, "could not read the request body"),
    };
    let body: Value = if body.is_empty() {
        Value::Null
    } else {
        match serde_json::from_slice(&body) {
            Ok(v) => v,
            Err(e) => return error(400, &format!("invalid JSON body: {e}")),
        }
    };
    match handle(&app, op.id, &params, &q, &body).await {
        Ok(_) if op.response == ResponseKind::Empty => respond(204, None),
        Ok(v) => respond(op.success, Some(&v)),
        Err(e) => error(e.0, &e.1),
    }
}

/// Compares without an early exit on the first differing byte, so the time
/// taken does not reveal how much of the password matched.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn route(m: &hyper::Method, path: &str) -> Option<(&'static OperationSpec, Vec<String>)> {
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    OPERATIONS
        .iter()
        .copied()
        .filter(|op| method(op.method) == *m)
        .filter_map(|op| {
            let tpl: Vec<&str> = op.path.trim_matches('/').split('/').collect();
            if tpl.len() != segs.len() {
                return None;
            }
            let mut params = Vec::new();
            for (t, s) in tpl.iter().zip(&segs) {
                if t.starts_with('{') {
                    params.push(decode(s));
                } else if t != s {
                    return None;
                }
            }
            Some((op, params))
        })
        .min_by_key(|(_, p)| p.len())
}

fn method(m: Method) -> hyper::Method {
    match m {
        Method::Get => hyper::Method::GET,
        Method::Post => hyper::Method::POST,
        Method::Patch => hyper::Method::PATCH,
        Method::Delete => hyper::Method::DELETE,
    }
}

struct ApiErr(u16, String);

impl From<plasma_kernel::Error> for ApiErr {
    fn from(e: plasma_kernel::Error) -> Self {
        use plasma_kernel::Error as E;
        let status = match &e {
            E::UnknownSession(_) | E::UnknownCommand(_) | E::UnknownQuestion(_) => 404,
            E::NoModel(_) | E::Invalid(_) | E::Agent(_) => 400,
            E::QueueFull(_) | E::Busy(_) | E::QuestionClosed(_) => 409,
            E::Stopped | E::Unavailable(_) => 503,
            E::Store(_) | E::Provider(_) | E::Config(_) | E::ShellStart(_) => 500,
        };
        Self(status, e.to_string())
    }
}

impl From<plasma_store::Error> for ApiErr {
    fn from(e: plasma_store::Error) -> Self {
        Self(500, e.to_string())
    }
}

fn bad(msg: &str) -> ApiErr {
    ApiErr(400, msg.to_owned())
}

fn missing(msg: &str) -> ApiErr {
    ApiErr(404, msg.to_owned())
}

type Res = Result<Value, ApiErr>;

async fn handle(app: &App, op: &str, p: &[String], q: &Query, body: &Value) -> Res {
    let dir = || {
        q.get("location[directory]")
            .unwrap_or(&app.opts.dir)
            .to_owned()
    };
    let sid = || p.first().map_or("", String::as_str);
    match op {
        "mermaid.render" => mermaid::render(body).await,
        "server.info" => Ok(json!({
            "version": app.opts.version,
            "pid": std::process::id(),
            "urls": [app.url],
            "paths": { "tmp": std::env::temp_dir() },
        })),
        "model.selection.get" => {
            let (revision, model) = app.k.model_selection()?;
            Ok(json!({ "revision": revision, "model": model.as_deref().map(view::model_ref) }))
        }
        "model.selection.set" => {
            let update: plasma_protocol::ModelSelectionUpdate =
                serde_json::from_value(body.clone()).map_err(|e| bad(&e.to_string()))?;
            if update.model.is_none() && update.effort.is_none() {
                return Err(bad("a model or effort is required"));
            }
            let model = body.get("model").and_then(view::model_slug);
            let (revision, model) = app
                .k
                .select_model_for(
                    update.session_id.as_deref(),
                    model.as_deref(),
                    update.effort.as_deref(),
                )
                .await?;
            Ok(json!({ "revision": revision, "model": model.as_deref().map(view::model_ref) }))
        }
        "config.get" => Ok(json!([{
            "type": "document",
            "path": app.opts.config,
            "info": {
                "model": app.opts.model,
                "compaction": match app.k.compaction_buffer() {
                    plasma_kernel::Buffer::Tokens(n) => json!({ "buffer": n }),
                    plasma_kernel::Buffer::Percent(p) => json!({ "buffer_percent": p }),
                    plasma_kernel::Buffer::At(p) => json!({ "at": p }),
                },
            },
        }])),
        "compaction.settings.set" => {
            let at = body
                .get("at")
                .and_then(Value::as_u64)
                .ok_or_else(|| bad("at is required"))?;
            let b =
                plasma_kernel::Buffer::at(&format!("{at}%")).map_err(|e| bad(&e.to_string()))?;
            if let Some(file) = &app.opts.config {
                plasma_kernel::skills::persist(file, "compaction", "at", &format!("\"{at}%\""))
                    .map_err(|e| ApiErr(500, e))?;
            }
            app.k.set_compaction_buffer(b);
            Ok(json!({ "data": { "at": at } }))
        }
        "location.get" => Ok(view::location(&dir())),
        "location.reload" => {
            for c in app.k.cells() {
                plasma_provider::forget(&app.k.discovery_dir(), &c);
            }
            aclp::reload(app, &dir())?;
            mcp::reload(app, &dir()).await?;
            Ok(Value::Null)
        }
        "session.background" => Ok(Value::Null),
        "vcs.get" => Ok(json!({ "data": {
            "provider": "git",
            "branch": { "current": git(&dir(), &["rev-parse", "--abbrev-ref", "HEAD"]).await.map(|s| s.trim().to_owned()) },
        }})),
        "vcs.status" => {
            Ok(json!({ "location": { "directory": dir() }, "data": vcs_status(&dir()).await }))
        }
        "fs.find" => {
            let d = dir();
            let query = q.get("query").unwrap_or("").to_owned();
            let limit = limit(q)?.unwrap_or(50);
            let root = d.clone();
            let data = find(root.into(), query, limit, plasma_tools::home()).await;
            Ok(json!({ "location": { "directory": d }, "data": data }))
        }
        "reference.list" => Ok(json!({ "location": { "directory": dir() }, "data": [] })),
        "model.list" => {
            Ok(json!({ "location": { "directory": dir() }, "data": models(app).await }))
        }
        "agent.list" => {
            let data: Vec<Value> = app
                .k
                .agent_defs(Path::new(&dir()))
                .into_iter()
                .map(|d| {
                    json!({
                        "id": d.name,
                        "name": d.name,
                        "description": d.description,
                        "model": d.model.as_deref().map(view::model_ref),
                        "permissions": [],
                    })
                })
                .collect();
            Ok(json!({ "location": { "directory": dir() }, "data": data }))
        }
        "task.list" => {
            app.session(sid()).await?;
            let tasks = app.k.tasks(sid()).await?;
            let data = app
                .blocking(move |r| {
                    tasks
                        .iter()
                        .map(|t| task_row(r, t))
                        .collect::<Result<Vec<_>, _>>()
                })
                .await?;
            Ok(json!({ "data": data }))
        }
        "task.get" => app.task(app.find_task(sid()).await?).await,
        "task.cancel" => {
            let t = app.find_task(sid()).await?;
            app.k.cancel_task(&t.id);
            app.task(t).await
        }
        "task.restart" => app.task(app.k.restart_task(sid()).await?).await,
        o if UNSUPPORTED.contains(&o) => {
            Err(missing(&format!("{o} is not available in this build")))
        }
        o if o.starts_with("workflow.") => flows::handle(app, o, p, q, body).await,
        o if o.starts_with("aclp.") => aclp::handle(app, o, p, &dir(), body).await,
        o @ ("mcp.list"
        | "mcp.server.get"
        | "mcp.server.set"
        | "mcp.server.remove"
        | "mcp.server.login"
        | "mcp.server.logout"
        | "mcp.import.list"
        | "mcp.import.run"
        | "experimental.mcp.connect"
        | "experimental.mcp.disconnect") => mcp::handle(app, o, p, &dir(), body).await,
        o if o.starts_with("stem.") => stem::handle(app, o, p, body).await,
        o @ ("command.list" | "skill.list" | "session.command" | "skill.settings.get"
        | "skill.settings.set") => skills::handle(app, o, p, &dir(), body).await,
        o if o.starts_with("integration.") => login::handle(app, o, p, &dir(), body).await,
        "session.list" => {
            let asc = asc(q)?;
            let limit = limit(q)?;
            let archived = q.get("archived") == Some("true");
            let tree = q.get("tree") == Some("true");
            app.blocking(move |r| {
                let mut all = r.sessions()?.val;
                all.retain(|s| tree || s.parent_id.is_none());
                all.retain(|s| archived || !is_archived(s));
                all.sort_by_key(|s| std::cmp::Reverse(s.updated));
                if asc {
                    all.reverse();
                }
                let limit = limit.unwrap_or(all.len());
                let mut resumed = HashMap::new();
                if tree {
                    for task in plasma_kernel::attached_tasks(r)? {
                        resumed.insert(task.session_id, task.parent_id);
                    }
                }
                let data: Vec<Value> = if tree {
                    let by_id: HashMap<_, _> = all.iter().map(|s| (s.id.as_str(), s)).collect();
                    let mut include = HashSet::new();
                    for session in all.iter().take(limit) {
                        let mut next = Some(session);
                        while let Some(s) = next {
                            if !include.insert(s.id.as_str()) {
                                break;
                            }
                            next = resumed
                                .get(&s.id)
                                .or(s.parent_id.as_ref())
                                .and_then(|id| by_id.get(id.as_str()).copied());
                        }
                    }
                    all.iter()
                        .filter(|s| include.contains(s.id.as_str()))
                        .collect::<Vec<_>>()
                } else {
                    all.iter().take(limit).collect()
                }
                .into_iter()
                .map(|s| {
                    let mut row = view::session(
                        s,
                        &view::totals(&r.aggregate_of(&s.id, &view::USAGE_KINDS)?),
                    );
                    if let Some(parent) = resumed.get(&s.id) {
                        row["resumedParentID"] = json!(parent);
                    }
                    Ok(row)
                })
                .collect::<Result<_, ApiErr>>()?;
                Ok(json!({ "data": data, "cursor": {} }))
            })
            .await
        }
        "session.active" => {
            let running: serde_json::Map<String, Value> = app
                .blocking(|r| Ok(r.sessions()?.val))
                .await?
                .into_iter()
                .filter(|s| s.status == "running")
                .map(|s| (s.id, json!({})))
                .collect();
            Ok(json!({ "data": running }))
        }
        "session.create" => {
            if let Some(id) = body.get("id").and_then(Value::as_str) {
                return match app.info(id).await {
                    Ok(v) => Ok(json!({ "data": v })),
                    Err(_) => Err(bad(
                        "session ids are assigned by the server; an id may only name an existing session",
                    )),
                };
            }
            let directory = body
                .pointer("/location/directory")
                .and_then(Value::as_str)
                .map_or_else(dir, str::to_owned);
            if !Path::new(&directory).is_absolute() || !Path::new(&directory).is_dir() {
                return Err(bad(&format!("{directory} is not an absolute directory")));
            }
            let id = app
                .k
                .create(NewSession {
                    directory,
                    model: body.get("model").and_then(view::model_slug),
                    agent: body.get("agent").and_then(Value::as_str).map(str::to_owned),
                    ..NewSession::default()
                })
                .await?;
            Ok(json!({ "data": app.info(&id).await? }))
        }
        "session.get" => Ok(json!({ "data": app.info(sid()).await? })),
        "session.contextBreakdown" => Ok(json!({ "data": app.k.context(sid()).await? })),
        "session.tools" => Ok(json!({ "data": app.k.inspect_tools(sid()).await? })),
        "session.input.get" => {
            let session = sid().to_owned();
            let request = p[1].to_owned();
            app.blocking(move |r| {
                need(r, &session)?;
                Ok(json!({ "data": r.input(&session, &request)?.val }))
            })
            .await
        }
        "session.message.list" => {
            let asc = asc(q)?;
            let limit = limit(q)?.unwrap_or(100);
            if limit == 0 {
                return Err(bad("limit must be at least 1"));
            }
            let limit = limit.min(MAX_PAGE);
            let cursor = q.get("cursor").map(str::to_owned);
            let sid = sid().to_owned();
            app.blocking(move |r| {
                need(r, &sid)?;
                let snapshot = r.message_page(&sid, asc, cursor.as_deref(), limit)?;
                let mut page = snapshot.val.ok_or_else(|| {
                    bad(&format!(
                        "unknown cursor {}",
                        cursor.as_deref().unwrap_or_default()
                    ))
                })?;
                view::hydrate_reasoning_ordinals(r, &mut page.messages, snapshot.at)?;
                let mut data = view::messages(&page.messages, &page.events);
                if asc {
                    data.reverse();
                }
                Ok(json!({ "data": data, "cursor": { "next": page.next } }))
            })
            .await
        }
        "session.prompt" => {
            let text = body
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("text is required"))?;
            let given = body.get("id").and_then(Value::as_str);
            let rid = given.map_or_else(|| id("inbox"), str::to_owned);
            if given.is_some() {
                // The kernel keys a prompt as `prompt:{session}:{request}`.
                let suffix = format!(":{rid}");
                let owner = app
                    .blocking(move |r| Ok(r.owner("prompt:", &suffix)?))
                    .await?;
                if owner.as_deref().is_some_and(|o| o != sid()) {
                    return Err(ApiErr(
                        409,
                        format!("prompt id {rid} belongs to another session"),
                    ));
                }
            }
            let steer = match body.get("delivery").and_then(Value::as_str) {
                None | Some("steer") => true,
                Some("queue") => false,
                Some(d) => return Err(bad(&format!("delivery must be steer or queue, not {d}"))),
            };
            let files = attachments(body.get("files")).await?;
            let adm = app.k.prompt_files(sid(), &rid, text, files, steer).await?;
            let (text, created) = if adm == Admission::Duplicate {
                app.queued(sid(), &rid).await?
            } else {
                (text.to_owned(), events::now())
            };
            Ok(json!({ "data": {
                "id": rid,
                "sessionID": sid(),
                "time": { "created": created },
                "type": "user",
                "payload": { "text": text },
                "delivery": if adm == Admission::Started || steer { "steer" } else { "queue" },
            }}))
        }
        "session.switchModel" => {
            let m = body
                .get("model")
                .and_then(view::model_slug)
                .ok_or_else(|| bad("model needs id and providerID"))?;
            app.k.set_model(sid(), &m).await?;
            Ok(Value::Null)
        }
        "session.update" => {
            if let Some(t) = body.get("title").and_then(Value::as_str) {
                app.k.set_title(sid(), t).await?;
            }
            if let Some(m) = body.get("metadata").filter(|m| m.is_object()) {
                app.k.set_metadata(sid(), m.clone()).await?;
            }
            Ok(Value::Null)
        }
        "session.synthetic" => {
            let text = body
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("text is required"))?;
            let rid = id("inbox");
            let description = body
                .get("description")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let metadata = body.get("metadata").cloned();
            app.k
                .synthetic(sid(), &rid, text, description, metadata, true)
                .await?;
            Ok(Value::Null)
        }
        "session.interrupt" => {
            app.session(sid()).await?;
            Ok(json!({ "interrupted": app.k.interrupt(sid()) }))
        }
        "session.retry" => {
            if !app.k.retry_now(sid()) {
                app.k.retry(sid()).await?;
            }
            Ok(json!({ "retried": true }))
        }
        "session.compact" => {
            let id = app.k.compact(sid()).await?;
            Ok(json!({ "data": {
                "id": id,
                "sessionID": sid(),
                "time": { "created": events::now() },
                "type": "compaction",
                "payload": {},
                "delivery": "queue",
            }}))
        }
        "experimental.session.wait" => {
            app.session(sid()).await?;
            while app.k.running(sid()) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(Value::Null)
        }
        "session.permission.list" => {
            Ok(json!({ "data": app.requests(sid(), "permission").await? }))
        }
        "session.form.list" => Ok(json!({ "data": app.requests(sid(), "question").await? })),
        "permission.request.list" => {
            let data = app
                .blocking(|r| {
                    let mut data = Vec::new();
                    for s in r
                        .sessions()?
                        .val
                        .into_iter()
                        .filter(|s| s.status == "running")
                    {
                        data.extend(requests(r, &s.id, "permission")?);
                    }
                    Ok(data)
                })
                .await?;
            Ok(json!({ "location": { "directory": dir() }, "data": data }))
        }
        "session.permission.reply" => {
            let rid = p.get(1).map_or("", String::as_str);
            let decision = body.get("decision").and_then(Value::as_str);
            if !matches!(decision, Some("always" | "once" | "reject")) {
                return Err(bad("decision must be once, always or reject"));
            }
            if app.request(sid(), rid).await?.is_none() {
                return Err(missing(&format!("request {rid} is not open in {}", sid())));
            }
            let reply = match decision {
                Some("always") => {
                    let project = body.get("scope").and_then(Value::as_str) == Some("project");
                    return reply_or_missing(app.k.grant(rid, project).await?, rid);
                }
                Some("once") => Reply::Allow,
                _ => Reply::Deny(
                    body.get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                ),
            };
            reply_or_missing(app.k.reply(rid, reply), rid)
        }
        "session.form.reply" => {
            let rid = p.get(1).map_or("", String::as_str);
            let asked = app.k.question(rid).await?;
            if asked.question.session_id != sid() {
                return Err(missing(&format!("no open form {rid}")));
            }
            app.k
                .answer_question(rid, body.get("answer").unwrap_or(&Value::Null))
                .await?;
            Ok(Value::Null)
        }
        "question.list" => {
            let data: Vec<Value> = app
                .k
                .questions()
                .await?
                .iter()
                .map(view::question)
                .collect();
            Ok(json!({ "data": data }))
        }
        "question.reply" => {
            let rid = p.first().map_or("", String::as_str);
            app.k
                .answer_question(rid, body.get("answer").unwrap_or(&Value::Null))
                .await?;
            Ok(Value::Null)
        }
        "question.cancel" => {
            app.k
                .dismiss_question(p.first().map_or("", String::as_str))
                .await?;
            Ok(Value::Null)
        }
        "session.shell" => {
            let (value, background) = match (body.get("command"), body.get("backgroundCommand")) {
                (Some(value), None) => (value, false),
                (None, Some(value)) => (value, true),
                _ => return Err(bad("send exactly one of command or backgroundCommand")),
            };
            let cmd = value
                .as_str()
                .filter(|c| !c.trim().is_empty())
                .ok_or_else(|| bad("command must be a nonempty string"))?;
            app.k.user_shell(sid(), cmd, background).await?;
            Ok(Value::Null)
        }
        "session.diff" => {
            let d = app.session(sid()).await?.directory;
            Ok(json!({ "data": vcs_status(&d).await }))
        }
        "session.move" => {
            let d = body
                .get("directory")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("directory is required"))?;
            app.k.move_to(sid(), d).await?;
            Ok(Value::Null)
        }
        "session.inbox.cancel" => {
            let rid = p.get(1).map_or("", String::as_str);
            if app.k.cancel_queued(sid(), rid).await? {
                return Ok(Value::Null);
            }
            Err(missing(&format!("prompt {rid} is not queued")))
        }
        "session.form.cancel" => {
            let rid = p.get(1).map_or("", String::as_str);
            let asked = app.k.question(rid).await?;
            if asked.question.session_id != sid() {
                return Err(missing(&format!("no open form {rid}")));
            }
            app.k.dismiss_question(rid).await?;
            Ok(Value::Null)
        }
        other => Err(ApiErr(500, format!("{other} has no handler"))),
    }
}

fn reply_or_missing(ok: bool, rid: &str) -> Res {
    if ok {
        return Ok(Value::Null);
    }
    Err(missing(&format!("request {rid} is not open")))
}

impl App {
    /// Runs a store read on the blocking pool with a reader of its own, so a
    /// long history never stalls the runtime or another request's read.
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Reader) -> Result<T, ApiErr> + Send + 'static,
    ) -> Result<T, ApiErr> {
        let slot = Arc::clone(&self.slots)
            .acquire_owned()
            .await
            .map_err(|e| ApiErr(500, e.to_string()))?;
        let idle = self
            .readers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        let r = match idle {
            Some(r) => r,
            None => self.k.reader().await?,
        };
        let (r, out) = tokio::task::spawn_blocking(move || {
            let out = f(&r);
            drop(slot);
            (r, out)
        })
        .await
        .map_err(|e| ApiErr(500, e.to_string()))?;
        let mut idle = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
        if idle.len() < IDLE_READERS {
            idle.push(r);
        }
        out
    }

    async fn info(&self, sid: &str) -> Res {
        let sid = sid.to_owned();
        self.blocking(move |r| {
            let s = need(r, &sid)?;
            Ok(view::session(
                &s,
                &view::totals(&r.aggregate_of(&sid, &view::USAGE_KINDS)?),
            ))
        })
        .await
    }

    async fn task(&self, t: plasma_kernel::Task) -> Res {
        self.blocking(move |r| task_row(r, &t)).await
    }

    async fn find_task(&self, id: &str) -> Result<plasma_kernel::Task, ApiErr> {
        self.k
            .task(id)
            .await?
            .ok_or_else(|| missing(&format!("unknown task {id}")))
    }

    async fn session(&self, sid: &str) -> Result<plasma_kernel::Session, ApiErr> {
        let sid = sid.to_owned();
        self.blocking(move |r| need(r, &sid)).await
    }

    async fn requests(&self, sid: &str, kind: &'static str) -> Result<Vec<Value>, ApiErr> {
        let sid = sid.to_owned();
        self.blocking(move |r| requests(r, &sid, kind)).await
    }

    async fn request(&self, sid: &str, rid: &str) -> Result<Option<Value>, ApiErr> {
        let (sid, rid) = (sid.to_owned(), rid.to_owned());
        self.blocking(move |r| {
            Ok(
                view::open_requests(&r.aggregate_of(&sid, &view::REQUEST_KINDS)?)
                    .into_iter()
                    .find(|e| has_request(e, &rid))
                    .map(|e| e.data.clone()),
            )
        })
        .await
    }

    /// The text and admission time of a prompt the session already queued.
    async fn queued(&self, sid: &str, rid: &str) -> Result<(String, i64), ApiErr> {
        let (sid, rid) = (sid.to_owned(), rid.to_owned());
        self.blocking(move |r| {
            r.aggregate_of(&sid, &[plasma_kernel::kind::PROMPT_QUEUED])?
                .into_iter()
                .find(|e| has_request(e, &rid))
                .map(|e| {
                    let text = e.data.get("text").and_then(Value::as_str).unwrap_or("");
                    (text.to_owned(), e.created)
                })
                .ok_or_else(|| missing(&format!("prompt {rid} is not in {sid}")))
        })
        .await
    }
}

fn task_row(r: &Reader, t: &plasma_kernel::Task) -> Res {
    if t.session_id.is_empty() {
        return Ok(view::task(t, None));
    }
    let u = view::totals(&r.aggregate_of(&t.session_id, &view::USAGE_KINDS)?);
    Ok(view::task(t, Some(&u)))
}

fn need(r: &Reader, sid: &str) -> Result<plasma_kernel::Session, ApiErr> {
    r.session(sid)?
        .val
        .ok_or_else(|| missing(&format!("unknown session {sid}")))
}

fn has_request(e: &plasma_store::Event, rid: &str) -> bool {
    e.data.get("request_id").and_then(Value::as_str) == Some(rid)
}

fn requests(r: &Reader, sid: &str, kind: &str) -> Result<Vec<Value>, ApiErr> {
    let evs = r.aggregate_of(sid, &view::REQUEST_KINDS)?;
    Ok(view::open_requests(&evs)
        .into_iter()
        .filter(|e| e.data.get("type").and_then(Value::as_str) == Some(kind))
        .map(|e| match kind {
            "question" => view::form(sid, &e.data, e.created),
            _ => view::permission(sid, &e.data),
        })
        .collect())
}

const MAX_PAGE: usize = 1000;

fn limit(q: &Query) -> Result<Option<usize>, ApiErr> {
    q.get("limit")
        .map(|l| {
            l.parse()
                .map_err(|_| bad(&format!("limit must be a non-negative integer, not {l}")))
        })
        .transpose()
}

fn is_archived(s: &plasma_store::Session) -> bool {
    s.metadata
        .as_ref()
        .and_then(|m| m.get("archived"))
        .and_then(Value::as_bool)
        == Some(true)
}

fn asc(q: &Query) -> Result<bool, ApiErr> {
    match q.get("order") {
        None | Some("desc") => Ok(false),
        Some("asc") => Ok(true),
        Some(o) => Err(bad(&format!("order must be asc or desc, not {o}"))),
    }
}

/// One stream per connection. It subscribes and reads the head before
/// `server.connected`, so nothing commits unseen between the two, and skips
/// durable events at or below the newest cursor it already sent. Anything it
/// cannot deliver (a lagging subscriber, a failed read) becomes `stream.reset`
/// and the client refetches.
async fn events(app: Arc<App>, after: Option<i64>, kill: CancellationToken) -> Response<Body> {
    let mut rx = app.k.subscribe();
    let last = match after {
        Some(a) => a,
        None => match app.blocking(|r| Ok(r.head()?)).await {
            Ok(h) => h,
            Err(e) => return error(503, &e.1),
        },
    };
    let (tx, out) = mpsc::channel::<Bytes>(256);
    let sink = Sink { tx, kill };
    let guard = Subscriber::new(&app.opts.clients);
    tokio::spawn(async move {
        let mut st = Stream {
            last,
            ..Stream::default()
        };
        let connected = events::envelope("connected", "server.connected", 0, json!({}), None);
        if !sink.send(line(None, &connected)).await {
            return;
        }
        let low = app.k.resources_low();
        if low["low"].as_array().is_some_and(|l| !l.is_empty()) {
            let frame = events::envelope(
                &events::unique("live"),
                "server.resources",
                events::now(),
                low,
                None,
            );
            if !sink.send(line(None, &frame)).await {
                return;
            }
        }
        if after.is_some() && !st.catch_up(&app, &sink).await {
            return;
        }
        loop {
            let due = st.tr.next_flush();
            let sig = tokio::select! {
                r = rx.recv() => r,
                () = tokio::time::sleep(HEARTBEAT) => {
                    if !sink.send(Bytes::from_static(b": ping\n\n")).await {
                        return;
                    }
                    continue;
                }
                () = async {
                    match due {
                        Some(at) => tokio::time::sleep_until(at.into()).await,
                        None => std::future::pending().await,
                    }
                } => {
                    for o in st.tr.flush(std::time::Instant::now()) {
                        if !sink.send(line(o.seq, &o.json)).await {
                            return;
                        }
                    }
                    continue;
                }
            };
            let sig = match sig {
                Ok(s) => s,
                Err(broadcast::error::RecvError::Lagged(_)) => {
                    let head = st.last;
                    if !st.catch_up(&app, &sink).await
                        || !sink.send(reset_frame(head, st.last)).await
                    {
                        return;
                    }
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => return,
            };
            let frames = match sig {
                Signal::Durable(e) => {
                    if e.stream_seq <= st.last {
                        continue;
                    }
                    st.last = e.stream_seq;
                    match st.read(&app, move |st, r| st.durable(r, &e)).await {
                        Some(Some(frames)) => frames,
                        Some(None) => {
                            sink.send(reset_frame(st.last, st.last)).await;
                            return;
                        }
                        None => return,
                    }
                }
                live => st
                    .tr
                    .signal(&live)
                    .iter()
                    .map(|o| line(o.seq, &o.json))
                    .collect(),
            };
            for b in frames {
                if !sink.send(b).await {
                    return;
                }
            }
        }
    });
    let stream = futures_util::stream::unfold((out, guard), |(mut rx, g)| async move {
        rx.recv()
            .await
            .map(|b| (Ok::<_, Infallible>(Frame::data(b)), (rx, g)))
    });
    Response::builder()
        .status(StatusCode::OK)
        .header(hyper::header::CONTENT_TYPE, "text/event-stream")
        .header(hyper::header::CACHE_CONTROL, "no-store")
        .body(BodyExt::boxed(StreamBody::new(stream)))
        .unwrap_or_else(|_| error(500, "could not build the event stream"))
}

fn reset_frame(floor: i64, head: i64) -> Bytes {
    let v = events::envelope(
        &events::unique("reset"),
        "stream.reset",
        events::now(),
        json!({ "floor": floor, "head": head }),
        None,
    );
    line(None, &v)
}

/// How long an event stream waits on a client that has stopped reading
/// before it closes the connection and frees what the stream holds.
#[cfg(not(test))]
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
#[cfg(test)]
const WRITE_TIMEOUT: Duration = Duration::from_millis(500);

/// The write side of one event stream.
struct Sink {
    tx: mpsc::Sender<Bytes>,
    kill: CancellationToken,
}

impl Sink {
    /// False when the stream should end: the client is gone, or it did not
    /// read for [`WRITE_TIMEOUT`] and its connection is now closed.
    async fn send(&self, b: Bytes) -> bool {
        match tokio::time::timeout(WRITE_TIMEOUT, self.tx.send(b)).await {
            Ok(sent) => sent.is_ok(),
            Err(_) => {
                self.kill.cancel();
                false
            }
        }
    }
}

/// What one event stream carries between reads: how events become frames,
/// the workflow runs it has folded and the newest cursor it sent.
#[derive(Default)]
struct Stream {
    tr: Translator,
    runs: Runs,
    last: i64,
}

impl Stream {
    /// Runs a store read on the blocking pool with the stream's state. `None`
    /// when the pool failed, which leaves the state empty: end the stream.
    async fn read<T: Send + 'static>(
        &mut self,
        app: &App,
        f: impl FnOnce(&mut Stream, &Reader) -> T + Send + 'static,
    ) -> Option<T> {
        let mut st = std::mem::take(self);
        let (st, out) = app
            .blocking(move |r| {
                let out = f(&mut st, r);
                Ok((st, out))
            })
            .await
            .ok()?;
        *self = st;
        Some(out)
    }

    /// Sends every durable event after `last`; a cursor the store no longer
    /// holds, or a failed read, becomes an explicit `stream.reset`. False when
    /// the stream should end.
    async fn catch_up(&mut self, app: &App, sink: &Sink) -> bool {
        loop {
            let Some((frames, more)) = self.read(app, |st, r| st.pull(r)).await else {
                return false;
            };
            for b in frames {
                if !sink.send(b).await {
                    return false;
                }
            }
            if !more {
                return true;
            }
        }
    }

    /// The frames of the next page of durable events, and whether a page
    /// after it may hold more.
    fn pull(&mut self, r: &Reader) -> (Vec<Bytes>, bool) {
        let evs = match r.events_after(self.last, BACKLOG_PAGE) {
            Ok(Tail::Events(evs)) => evs,
            Ok(Tail::Reset { floor, head }) => {
                self.last = head;
                self.runs.clear();
                return (vec![reset_frame(floor, head)], false);
            }
            Err(_) => {
                let head = r.head().unwrap_or(self.last);
                let floor = self.last;
                self.last = head.max(self.last);
                self.runs.clear();
                return (vec![reset_frame(floor, head)], false);
            }
        };
        let mut frames = Vec::new();
        for e in &evs {
            self.last = e.stream_seq;
            match self.durable(r, e) {
                Some(f) => frames.extend(f),
                None => {
                    frames.push(reset_frame(self.last, self.last));
                    return (frames, false);
                }
            }
        }
        (frames, !evs.is_empty())
    }

    /// The frames of one durable event; `None` when a read it needed failed.
    fn durable(&mut self, r: &Reader, e: &plasma_store::Event) -> Option<Vec<Bytes>> {
        let mut frames: Vec<Bytes> = self
            .tr
            .with_input(r, e)
            .ok()?
            .iter()
            .map(|o| line(o.seq, &o.json))
            .collect();
        frames.extend(workflow_frames(r, &mut self.runs, e));
        Some(frames)
    }
}

/// Running runs this stream has folded, keyed by run ID.
type Runs = HashMap<String, plasma_workflow::Detail>;

/// A workflow event is folded with its run's history, so a client gets whole
/// run and step snapshots. A running run's view is kept and advanced one
/// event at a time; any other run is folded again from the store, up to this
/// event, when it next changes. Only the last frame carries the event's
/// cursor, so a client resuming from it has seen every frame of the event.
fn workflow_frames(r: &Reader, runs: &mut Runs, e: &plasma_store::Event) -> Vec<Bytes> {
    if !e.kind.starts_with("workflow.") {
        return Vec::new();
    }
    let d = match runs.remove(&e.aggregate_id) {
        Some(mut d) => {
            d.apply(e);
            d
        }
        None => {
            let history: Vec<_> = r
                .aggregate(&e.aggregate_id)
                .unwrap_or_default()
                .into_iter()
                .filter(|h| h.stream_seq <= e.stream_seq)
                .collect();
            let Some(d) = plasma_workflow::fold(&history) else {
                return Vec::new();
            };
            d
        }
    };
    let ups = flows::updates(e, &d);
    let n = ups.len();
    let frames = ups
        .into_iter()
        .enumerate()
        .map(|(i, (t, data))| {
            let v = events::envelope(&format!("{}:w{i}", e.id), t, e.created, data, Some(e));
            line((i + 1 == n).then_some(e.stream_seq), &v)
        })
        .collect();
    if d.run.status == plasma_workflow::Status::Running {
        runs.insert(e.aggregate_id.clone(), d);
    }
    frames
}

fn line(seq: Option<i64>, v: &Value) -> Bytes {
    let mut s = String::new();
    if let Some(seq) = seq {
        s.push_str(&format!("id: {seq}\n"));
    }
    s.push_str("data: ");
    s.push_str(&v.to_string());
    s.push_str("\n\n");
    Bytes::from(s)
}

fn respond(status: u16, v: Option<&Value>) -> Response<Body> {
    let mut b = Response::builder().status(status);
    let body = match v {
        Some(v) => {
            b = b.header(hyper::header::CONTENT_TYPE, "application/json");
            Bytes::from(v.to_string())
        }
        None => Bytes::new(),
    };
    b.body(BodyExt::boxed(Full::new(body)))
        .unwrap_or_else(|_| Response::new(BodyExt::boxed(Full::new(Bytes::new()))))
}

fn error(status: u16, msg: &str) -> Response<Body> {
    respond(status, Some(&json!({ "message": msg })))
}

/// Prompt `files` (`file://` URIs) read as text, each capped. A file that
/// cannot be read fails the prompt; binary content is replaced by a note.
async fn attachments(files: Option<&Value>) -> Result<Vec<Attachment>, ApiErr> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    for f in files.and_then(Value::as_array).into_iter().flatten() {
        let uri = f.get("uri").and_then(Value::as_str).unwrap_or("");
        let path = decode(
            uri.strip_prefix("file://")
                .ok_or_else(|| bad(&format!("unsupported attachment {uri}")))?,
        );
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| bad(&format!("cannot read {path}: {e}")))?;
        let len = file.metadata().await.map_or(0, |m| m.len());
        let mut buf = Vec::new();
        file.take(ATTACHMENT_CAP)
            .read_to_end(&mut buf)
            .await
            .map_err(|e| bad(&format!("cannot read {path}: {e}")))?;
        let mut text = if buf.contains(&0) {
            "(binary file not shown)".to_owned()
        } else {
            String::from_utf8_lossy(&buf).into_owned()
        };
        if len > ATTACHMENT_CAP {
            text.push_str(&format!("\n(truncated at {ATTACHMENT_CAP} of {len} bytes)"));
        }
        out.push(Attachment { path, text });
    }
    Ok(out)
}

/// Each cell's configured models, else the ones its provider currently lists once it
/// has a credential, and the default model first. A listed model's limits
/// fill what the cell and the built-in table leave unknown.
async fn models(app: &App) -> Vec<Value> {
    let cells = app.k.cells();
    let want: Vec<&Cell> = cells.iter().filter(|c| c.models.is_empty()).collect();
    let http = plasma_provider::http_client().ok();
    let dir = app.k.discovery_dir();
    let found = futures_util::future::join_all(want.into_iter().map(|c| async {
        let http = http.as_ref()?;
        let key = plasma_provider::key(http, c, app.k.cred_dir()).await.ok()?;
        let models = tokio::time::timeout(
            Duration::from_secs(10),
            plasma_provider::discover(http, c, key.as_ref(), Some(&dir)),
        )
        .await
        .ok()?
        .ok()?;
        Some((c.name.clone(), models))
    }))
    .await;
    let mut listed: HashMap<_, _> = found.into_iter().flatten().collect();
    let mut rows: Vec<(String, Listed)> = cells
        .iter()
        .flat_map(|c| {
            let models = if c.models.is_empty() {
                listed.remove(&c.name).unwrap_or_default()
            } else {
                c.models
                    .iter()
                    .map(|m| Listed {
                        id: m.id.clone(),
                        ..Listed::default()
                    })
                    .collect()
            };
            models.into_iter().map(|m| (c.name.clone(), m))
        })
        .collect();
    if let Some((provider, id)) = app
        .opts
        .model
        .as_deref()
        .and_then(|m| m.split('#').next())
        .and_then(|m| m.split_once('/'))
        && !rows.iter().any(|(p, m)| p == provider && m.id == id)
    {
        rows.insert(
            0,
            (
                provider.to_owned(),
                Listed {
                    id: id.to_owned(),
                    ..Listed::default()
                },
            ),
        );
    }
    rows.iter()
        .map(|(provider, m)| {
            let id = m.id.as_str();
            let spec = cells
                .iter()
                .find(|c| &c.name == provider)
                .map(|c| c.spec(id))
                .unwrap_or_default();
            let variants: Vec<Value> = spec
                .levels
                .efforts
                .iter()
                .map(|e| {
                    if spec.levels.default.as_ref() == Some(e) {
                        json!({ "id": e.as_str(), "default": true })
                    } else {
                        json!({ "id": e.as_str() })
                    }
                })
                .collect();
            json!({
                "id": id,
                "modelID": id,
                "providerID": provider,
                "name": id,
                "capabilities": { "tools": true, "input": ["text"], "output": ["text"] },
                "time": { "released": 0 },
                "cost": [],
                "status": "active",
                "enabled": true,
                "variants": variants,
                "limit": {
                    "context": spec.context.or(m.context).unwrap_or(0),
                    "output": spec.output.or(m.output).unwrap_or(0),
                },
            })
        })
        .collect()
}

async fn git(dir: &str, args: &[&str]) -> Option<String> {
    let out = tokio::process::Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(dir)
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

async fn vcs_status(dir: &str) -> Vec<Value> {
    let mut files: Vec<Value> = git(dir, &["diff", "--numstat", "HEAD"])
        .await
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            let add = it.next()?.parse::<u64>().unwrap_or(0);
            let del = it.next()?.parse::<u64>().unwrap_or(0);
            Some(json!({ "file": it.next()?, "additions": add, "deletions": del, "status": "modified" }))
        })
        .collect();
    for l in git(dir, &["status", "--porcelain=v1"])
        .await
        .unwrap_or_default()
        .lines()
    {
        let (code, file) = l.split_at(l.len().min(3));
        let state = match code.trim() {
            "??" | "A" => "added",
            "D" => "deleted",
            _ => continue,
        };
        match files.iter_mut().find(|f| f["file"] == file) {
            Some(f) => f["status"] = json!(state),
            None => {
                files.push(json!({ "file": file, "additions": 0, "deletions": 0, "status": state }))
            }
        }
    }
    files
}

/// Paths under `root` whose characters contain `query` in order, shortest
/// first. Ignore files are respected. The walk runs on a thread of its own: a
/// directory whose `open()` never returns costs that thread, and the paths
/// found by then are what the caller gets.
async fn find(root: PathBuf, query: String, limit: usize, home: Option<PathBuf>) -> Vec<Value> {
    log::debug!("fs.find walk root {}", root.display());
    let wait = Duration::from_secs(5);
    let found = Arc::new(Mutex::new((Vec::<(String, bool)>::new(), String::new())));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (walk_found, walk_root) = (found.clone(), root.clone());
    let spawned = std::thread::Builder::new()
        .name("walk".into())
        .spawn(move || {
            let q: Vec<char> = query
                .to_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let allows = plasma_tools::walk_allows(&walk_root, home.as_deref());
            for e in ignore::WalkBuilder::new(&walk_root)
                .filter_entry(move |e| allows(e.path()))
                .build()
                .flatten()
                .take(50_000)
            {
                let Some(rel) = e
                    .path()
                    .strip_prefix(&walk_root)
                    .ok()
                    .and_then(Path::to_str)
                else {
                    continue;
                };
                let mut f = walk_found.lock().unwrap_or_else(PoisonError::into_inner);
                f.1.clear();
                f.1.push_str(rel);
                if rel.is_empty() {
                    continue;
                }
                let lower = rel.to_lowercase();
                let mut it = lower.chars();
                if q.iter().all(|c| it.any(|x| x == *c)) {
                    f.0.push((rel.to_owned(), e.file_type().is_some_and(|t| t.is_dir())));
                }
            }
            let _ = tx.send(());
        });
    if spawned.is_ok() && tokio::time::timeout(wait, rx).await.is_err() {
        let at = found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1
            .clone();
        log::warn!("fs.find walk of {} timed out near {at}", root.display());
    }
    let mut hits = std::mem::take(&mut found.lock().unwrap_or_else(PoisonError::into_inner).0);
    hits.sort_by_key(|(p, _)| p.len());
    hits.into_iter()
        .take(limit)
        .map(|(p, d)| json!({ "path": p, "type": if d { "directory" } else { "file" } }))
        .collect()
}

struct Query(Vec<(String, String)>);

impl Query {
    fn parse(s: &str) -> Self {
        Self(
            s.split('&')
                .filter(|kv| !kv.is_empty())
                .map(|kv| {
                    let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
                    (decode(&k.replace('+', " ")), decode(&v.replace('+', " ")))
                })
                .collect(),
        )
    }

    fn get(&self, k: &str) -> Option<&str> {
        self.0.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str())
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = |x: u8| char::from(x).to_digit(16);
        match b[i] {
            b'%' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.extend(u8::try_from(h * 16 + l).ok());
                    i += 3;
                    continue;
                }
                _ => out.push(b'%'),
            },
            x => out.push(x),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Unique within the process and ordered by creation.
fn id(prefix: &str) -> String {
    static N: AtomicU64 = AtomicU64::new(0);
    format!(
        "{prefix}_{:011x}{:06x}",
        events::now(),
        N.fetch_add(1, Ordering::Relaxed) & 0xff_ffff
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::Semaphore;

    use super::{
        App, OPERATIONS, Opts, ResponseKind, UNSUPPORTED, accept_wait, find, method, route,
    };

    #[tokio::test]
    async fn find_skips_library_from_home_but_not_inside_it() {
        let home = tempfile::tempdir().unwrap();
        let lib = home.path().join("Library");
        std::fs::create_dir_all(lib.join("Containers/x")).unwrap();
        std::fs::write(lib.join("Containers/x/file"), "").unwrap();
        std::fs::write(home.path().join("normal"), "").unwrap();
        let h = Some(home.path().to_path_buf());
        let paths = |v: Vec<serde_json::Value>| {
            v.iter()
                .map(|x| x["path"].to_string())
                .collect::<Vec<_>>()
                .join(" ")
        };
        let out = paths(find(home.path().into(), String::new(), 100, h.clone()).await);
        assert!(out.contains("normal"), "{out}");
        assert!(!out.contains("Library"), "{out}");
        let out = paths(find(lib, String::new(), 100, h).await);
        assert!(out.contains("file"), "{out}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_dropped_request_keeps_its_read_slot_until_the_read_ends() {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let k = plasma_kernel::Kernel::open(
            &data,
            plasma_kernel::Config::new(Vec::new(), data.join("cred")),
        )
        .unwrap();
        let (clients, _) = tokio::sync::watch::channel(0);
        let app = Arc::new(App {
            auth: String::new(),
            k: k.clone(),
            opts: Opts {
                dir: String::new(),
                password: String::new(),
                version: String::new(),
                model: None,
                config: None,
                cells: tmp.path().join("cells"),
                oauth: plasma_provider::OAuth::default(),
                clients,
            },
            readers: Mutex::new(Vec::new()),
            slots: Arc::new(Semaphore::new(1)),
            url: String::new(),
            login: Mutex::new(None),
        });
        let (started_tx, started) = tokio::sync::oneshot::channel();
        let (end, end_rx) = std::sync::mpsc::channel::<()>();
        let call = {
            let app = Arc::clone(&app);
            tokio::spawn(async move {
                app.blocking(move |_| {
                    started_tx.send(()).unwrap();
                    end_rx.recv().unwrap();
                    Ok(())
                })
                .await
            })
        };
        started.await.unwrap();
        call.abort();
        assert!(call.await.is_err_and(|e| e.is_cancelled()));
        assert_eq!(app.slots.available_permits(), 0);
        end.send(()).unwrap();
        let permit = tokio::time::timeout(Duration::from_secs(10), app.slots.acquire())
            .await
            .unwrap()
            .unwrap();
        drop(permit);
        k.shutdown().await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_client_that_stops_reading_is_disconnected() {
        use std::io::{Read, Write};

        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        let mut store = plasma_store::Store::open(&data).unwrap();
        let ev = |id: String, kind: &str, data: serde_json::Value| plasma_store::NewEvent {
            id,
            aggregate_id: "s".into(),
            kind: kind.into(),
            version: 1,
            data,
        };
        let mut evs = vec![
            ev(
                "created".into(),
                plasma_store::kind::SESSION_CREATED,
                serde_json::json!({"title": "t", "directory": "/tmp"}),
            ),
            ev(
                "m".into(),
                plasma_store::kind::MESSAGE_CREATED,
                serde_json::json!({"id": "m", "role": "assistant"}),
            ),
        ];
        for i in 0..300 {
            evs.push(ev(
                format!("p{i}"),
                plasma_store::kind::MESSAGE_PART_UPDATED,
                serde_json::json!({
                    "message_id": "m", "id": format!("t{i}"), "kind": "text",
                    "data": {"text": "x".repeat(128 * 1024)},
                }),
            ));
        }
        store.append(evs).unwrap();
        drop(store);
        let k = plasma_kernel::Kernel::open(
            &data,
            plasma_kernel::Config::new(Vec::new(), data.join("cred")),
        )
        .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let stop = tokio_util::sync::CancellationToken::new();
        let (clients, mut watching) = tokio::sync::watch::channel(0);
        tokio::spawn(super::serve(
            k.clone(),
            listener,
            Opts {
                dir: String::new(),
                password: "pw".into(),
                version: String::new(),
                model: None,
                config: None,
                cells: tmp.path().join("cells"),
                oauth: plasma_provider::OAuth::default(),
                clients,
            },
            stop.clone(),
        ));
        let mut sock = std::net::TcpStream::connect(addr).unwrap();
        write!(
            sock,
            "GET /api/event?after=0 HTTP/1.1\r\nHost: x\r\nAuthorization: Basic cGxhc21hOnB3\r\n\r\n"
        )
        .unwrap();
        let wait = Duration::from_secs(10);
        tokio::time::timeout(wait, watching.wait_for(|n| *n == 1))
            .await
            .unwrap()
            .unwrap();
        let closed = tokio::time::timeout(wait, watching.wait_for(|n| *n == 0)).await;
        assert!(closed.is_ok(), "the stalled stream was never closed");
        sock.set_read_timeout(Some(wait)).unwrap();
        let mut buf = vec![0; 1 << 16];
        let ended = loop {
            match sock.read(&mut buf) {
                Ok(0) => break true,
                Ok(_) => {}
                Err(e) => break e.kind() == std::io::ErrorKind::ConnectionReset,
            }
        };
        assert!(ended, "the connection stayed open");
        stop.cancel();
        k.shutdown().await;
    }

    #[test]
    fn accept_errors_back_off_from_10ms_to_1s() {
        let mut wait = None;
        let mut seen = Vec::new();
        for _ in 0..9 {
            let next = accept_wait(wait);
            seen.push(next.as_millis());
            wait = Some(next);
        }
        assert_eq!(seen, [10, 20, 40, 80, 160, 320, 640, 1000, 1000]);
        assert_eq!(accept_wait(None), Duration::from_millis(10));
    }

    #[test]
    fn every_operation_is_handled_or_listed_unsupported() {
        let src = [
            include_str!("lib.rs"),
            include_str!("aclp.rs"),
            include_str!("flows.rs"),
            include_str!("login.rs"),
            include_str!("mcp.rs"),
            include_str!("skills.rs"),
            include_str!("stem.rs"),
        ]
        .concat();
        let arm = |id: &str| {
            [" =>", " |"]
                .iter()
                .any(|t| src.contains(&format!("\"{id}\"{t}")))
        };
        let drift: Vec<&str> = OPERATIONS
            .iter()
            .filter(|op| op.response != ResponseKind::Sse)
            .map(|op| op.id)
            .filter(|id| arm(id) == UNSUPPORTED.contains(id))
            .collect();
        assert!(
            drift.is_empty(),
            "neither handled nor unsupported, or both: {drift:?}"
        );
        let unknown: Vec<&&str> = UNSUPPORTED
            .iter()
            .filter(|id| !OPERATIONS.iter().any(|op| op.id == **id))
            .collect();
        assert!(unknown.is_empty(), "not protocol operations: {unknown:?}");
    }

    #[test]
    fn every_operation_path_routes_to_itself() {
        for op in OPERATIONS {
            let path = op
                .path
                .split('/')
                .map(|s| if s.starts_with('{') { "x" } else { s })
                .collect::<Vec<_>>()
                .join("/");
            let hit = route(&method(op.method), &path).map(|(o, _)| o.id);
            assert_eq!(hit, Some(op.id), "{path}");
        }
    }
}
