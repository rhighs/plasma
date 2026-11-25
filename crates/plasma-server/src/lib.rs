//! Local adapter from Plasma operations and events to a foreground kernel.

mod aclp;
mod events;
mod login;
mod mcp;
mod mermaid;
mod skills;
mod view;

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use plasma_kernel::{Admission, Attachment, Kernel, NewSession, Reply};
use plasma_protocol::{Client, EventClient, client::Backend};
use plasma_provider::{Listed, Provider};
use plasma_store::Reader;
use serde_json::{Value, json};
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;

const ATTACHMENT_CAP: u64 = 256 * 1024;

#[derive(Debug, Clone)]
pub struct Opts {
    /// The location used when a request names none.
    pub dir: String,
    pub version: String,
    pub model: Option<String>,
    pub config: Option<PathBuf>,
    /// Directory for custom provider configurations.
    pub providers: PathBuf,
    pub oauth: plasma_provider::OAuth,
}

/// Shared local operations and event subscriptions for one kernel.
#[derive(Clone)]
pub struct Local(Arc<App>);

struct App {
    k: Kernel,
    opts: Opts,
    /// Idle readers; each blocking read takes one or opens another.
    readers: Mutex<Vec<Reader>>,
    /// Blocking reads in flight, so readers stay under [`READERS`]. A permit
    /// goes with its read onto the blocking pool, so it outlives a request
    /// that was dropped.
    slots: Arc<Semaphore>,
    resources: Option<JoinHandle<()>>,
    login: Mutex<Option<login::Attempt>>,
}

const IDLE_READERS: usize = 4;

/// Readers the blocking reads hold at once; each holds a few file descriptors.
const READERS: usize = 8;

impl Local {
    pub fn new(kernel: Kernel, opts: Opts) -> Self {
        let (k, dir) = (kernel.clone(), opts.dir.clone());
        tokio::task::spawn_blocking(move || k.skills(Path::new(&dir)));
        let resources = kernel.resources_interval().map(|every| {
            let k = kernel.clone();
            tokio::spawn(async move {
                loop {
                    k.resources_tick().await;
                    tokio::time::sleep(every).await;
                }
            })
        });
        Self(Arc::new(App {
            k: kernel,
            opts,
            readers: Mutex::new(Vec::new()),
            slots: Arc::new(Semaphore::new(READERS)),
            resources,
            login: Mutex::new(None),
        }))
    }

    pub fn client(&self) -> Client {
        Client::new(self.clone())
    }

    pub fn events(&self) -> EventClient {
        let app = Arc::clone(&self.0);
        EventClient::new(move |after| events::subscribe(Arc::clone(&app), after))
    }
}

impl Backend for Local {
    fn call<'a>(
        &'a self,
        operation: &'static str,
        params: &'a [&str],
        query: &'a [(&str, String)],
        body: Value,
    ) -> Pin<Box<dyn Future<Output = plasma_protocol::Result<Value>> + Send + 'a>> {
        Box::pin(async move {
            handle(&self.0, operation, params, &Query(query), &body)
                .await
                .map_err(Into::into)
        })
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(resources) = &self.resources {
            resources.abort();
        }
    }
}

struct ApiErr(u16, String);

impl From<ApiErr> for plasma_protocol::Error {
    fn from(ApiErr(status, message): ApiErr) -> Self {
        match status {
            404 => Self::NotFound(message),
            409 => Self::Conflict(message),
            500..=599 => Self::Retryable(message),
            _ => Self::Rejected { status, message },
        }
    }
}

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

async fn handle(app: &App, op: &str, p: &[&str], q: &Query<'_>, body: &Value) -> Res {
    let dir = || {
        q.get("location[directory]")
            .unwrap_or(&app.opts.dir)
            .to_owned()
    };
    let sid = || p.first().copied().unwrap_or("");
    match op {
        "mermaid.render" => mermaid::render(body).await,
        "server.info" => Ok(json!({
            "version": app.opts.version,
            "pid": std::process::id(),
            "urls": [],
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
            for c in app.k.providers() {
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
        o if !plasma_protocol::supported(o) => {
            Err(missing(&format!("{o} is not available in this build")))
        }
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
            let request = p
                .get(1)
                .ok_or_else(|| bad("request id is required"))?
                .to_string();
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
            let rid = p.get(1).copied().unwrap_or("");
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
            let rid = p.get(1).copied().unwrap_or("");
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
            let rid = p.first().copied().unwrap_or("");
            app.k
                .answer_question(rid, body.get("answer").unwrap_or(&Value::Null))
                .await?;
            Ok(Value::Null)
        }
        "question.cancel" => {
            app.k
                .dismiss_question(p.first().copied().unwrap_or(""))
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
            let rid = p.get(1).copied().unwrap_or("");
            if app.k.cancel_queued(sid(), rid).await? {
                return Ok(Value::Null);
            }
            Err(missing(&format!("prompt {rid} is not queued")))
        }
        "session.form.cancel" => {
            let rid = p.get(1).copied().unwrap_or("");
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

fn limit(q: &Query<'_>) -> Result<Option<usize>, ApiErr> {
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

fn asc(q: &Query<'_>) -> Result<bool, ApiErr> {
    match q.get("order") {
        None | Some("desc") => Ok(false),
        Some("asc") => Ok(true),
        Some(o) => Err(bad(&format!("order must be asc or desc, not {o}"))),
    }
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

/// Configured models, or those the provider lists once authenticated, with the
/// default model first. Listed limits fill gaps in the config and built-in table.
async fn models(app: &App) -> Vec<Value> {
    let providers = app.k.providers();
    let want: Vec<&Provider> = providers.iter().filter(|c| c.models.is_empty()).collect();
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
    let mut rows: Vec<(String, Listed)> = providers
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
            let spec = providers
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

struct Query<'a>(&'a [(&'a str, String)]);

impl Query<'_> {
    fn get(&self, k: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(x, _)| *x == k)
            .map(|(_, v)| v.as_str())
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

    use plasma_protocol::{OPERATIONS, ResponseKind, UNSUPPORTED};

    use super::{App, Opts, find};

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
        let app = Arc::new(App {
            k: k.clone(),
            opts: Opts {
                dir: String::new(),
                version: String::new(),
                model: None,
                config: None,
                providers: tmp.path().join("cells"),
                oauth: plasma_provider::OAuth::default(),
            },
            readers: Mutex::new(Vec::new()),
            slots: Arc::new(Semaphore::new(1)),
            resources: None,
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

    #[test]
    fn every_operation_is_handled_or_listed_unsupported() {
        let src = [
            include_str!("lib.rs"),
            include_str!("aclp.rs"),
            include_str!("login.rs"),
            include_str!("mcp.rs"),
            include_str!("skills.rs"),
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
}
