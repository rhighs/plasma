//! Local adapter from Plasma operations and events to a foreground kernel.

mod aclp;
mod events;
mod login;
mod mcp;
mod providers;
mod skills;
mod view;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use plasma_kernel::{Admission, Attachment, Kernel, NewSession, Reply};
use plasma_protocol::client::{
    Backend, BoxFuture, CommandRequest, MessageListQuery, PromptFile, PromptRequest,
    SessionCreateRequest, SessionListQuery, SessionUpdate, SyntheticRequest,
};
use plasma_protocol::{
    AclpDraft, AclpInfo, AclpProbe, AgentInfo, AttemptStatus, Client, CommandInfo,
    CompactionSettings, ConfigEntry, ContextBreakdown, Error as ProtocolError, EventClient,
    FileDiff, FileEntry, FormAnswer, FormInfo, InboxUser, InputReceipt, IntegrationInfo,
    InterruptResponse, LocationInfo, LocationList, LocationQuery, McpCandidate, McpConfig,
    McpDraft, McpImported, McpLogin, McpSaved, McpServer, MessagePage, ModelInfo, ModelRef,
    ModelSelection, ModelSelectionUpdate, OAuthAttempt, PermissionReply, PermissionRequest,
    ProviderInfo, ProviderPatch, RetryResponse, ServerInfo, SessionInfo, SessionPage, SkillInfo,
    SkillSettings, SkillSettingsPatch, TaskInfo, ToolsInfo, VcsFileStatus, VcsInfo,
};
use plasma_provider::{Listed, Provider};
use plasma_store::Reader;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::task::JoinHandle;

const ATTACHMENT_CAP: u64 = 256 * 1024;
const MAX_PAGE: usize = 1000;

#[derive(Debug, Clone)]
pub struct Opts {
    /// The location used when a request names none.
    pub dir: String,
    pub version: String,
    pub model: Option<String>,
    pub config: Option<PathBuf>,
    pub oauth: plasma_provider::OAuth,
}

/// Shared local operations and event subscriptions for one kernel.
#[derive(Clone)]
pub struct Local(Arc<App>);

struct App {
    k: Kernel,
    opts: Opts,
    resources: Option<JoinHandle<()>>,
    login: Mutex<Option<login::Attempt>>,
    provider_lock: Mutex<()>,
    api_providers: Mutex<HashSet<String>>,
}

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
            resources,
            login: Mutex::new(None),
            provider_lock: Mutex::new(()),
            api_providers: Mutex::new(HashSet::new()),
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

impl Drop for App {
    fn drop(&mut self) {
        if let Some(resources) = &self.resources {
            resources.abort();
        }
    }
}

struct ApiErr(u16, String);

impl From<ApiErr> for ProtocolError {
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

fn dir_of(app: &App, location: Option<&LocationQuery>) -> String {
    location
        .and_then(LocationQuery::get)
        .unwrap_or(&app.opts.dir)
        .to_owned()
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, ProtocolError> {
    serde_json::from_value(value)
        .map_err(|e| ProtocolError::Malformed(format!("invalid local result: {e}")))
}

fn decode_data<T: DeserializeOwned>(mut value: Value) -> Result<T, ProtocolError> {
    if let Some(data) = value.as_object_mut().and_then(|m| m.remove("data")) {
        return decode(data);
    }
    decode(value)
}

fn model_ref_slug(m: &ModelRef) -> String {
    match &m.variant {
        Some(v) => format!("{}/{}#{v}", m.provider_id, m.id),
        None => format!("{}/{}", m.provider_id, m.id),
    }
}

impl Backend for Local {
    fn server_info(&self) -> BoxFuture<'_, plasma_protocol::Result<ServerInfo>> {
        Box::pin(async move {
            Ok(ServerInfo {
                version: self.0.opts.version.clone(),
                pid: std::process::id(),
                urls: Vec::new(),
                paths: plasma_protocol::ServerPaths {
                    tmp: std::env::temp_dir().to_string_lossy().into_owned(),
                },
            })
        })
    }

    fn model_selection(&self) -> BoxFuture<'_, plasma_protocol::Result<ModelSelection>> {
        Box::pin(async move {
            let (revision, model) = self.0.k.model_selection().map_err(ApiErr::from)?;
            decode(json!({ "revision": revision, "model": model.as_deref().map(view::model_ref) }))
        })
    }

    fn select_model<'a>(
        &'a self,
        update: &'a ModelSelectionUpdate,
    ) -> BoxFuture<'a, plasma_protocol::Result<ModelSelection>> {
        Box::pin(async move {
            if update.model.is_none() && update.effort.is_none() {
                return Err(bad("a model or effort is required").into());
            }
            let model = update.model.as_ref().map(model_ref_slug);
            let (revision, model) = self
                .0
                .k
                .select_model_for(
                    update.session_id.as_deref(),
                    model.as_deref(),
                    update.effort.as_deref(),
                )
                .await
                .map_err(ApiErr::from)?;
            decode(json!({ "revision": revision, "model": model.as_deref().map(view::model_ref) }))
        })
    }

    fn config<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<ConfigEntry>>> {
        Box::pin(async move {
            let compaction = match self.0.k.compaction_buffer() {
                plasma_kernel::Buffer::Tokens(n) => json!({ "buffer": n }),
                plasma_kernel::Buffer::Percent(p) => json!({ "buffer_percent": p }),
                plasma_kernel::Buffer::At(p) => json!({ "at": p }),
            };
            decode(json!([{
                "type": "document",
                "path": self.0.opts.config,
                "info": {
                    "model": self.0.opts.model,
                    "compaction": compaction,
                },
            }]))
        })
    }

    fn location<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<LocationInfo>> {
        Box::pin(async move { decode(view::location(&dir_of(&self.0, location))) })
    }

    fn vcs<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<VcsInfo>> {
        Box::pin(async move {
            let d = dir_of(&self.0, location);
            let current = git(&d, &["rev-parse", "--abbrev-ref", "HEAD"])
                .await
                .map(|s| s.trim().to_owned());
            Ok(VcsInfo {
                provider: Some("git".to_owned()),
                branch: plasma_protocol::VcsBranch {
                    current,
                    default: None,
                },
            })
        })
    }

    fn reload_location(&self) -> BoxFuture<'_, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let d = self.0.opts.dir.clone();
            for c in self.0.k.providers() {
                plasma_provider::forget(&self.0.k.discovery_dir(), &c);
            }
            aclp::reload(&self.0, &d)?;
            mcp::reload(&self.0, &d).await?;
            Ok(())
        })
    }

    fn sessions<'a>(
        &'a self,
        query: &'a SessionListQuery,
    ) -> BoxFuture<'a, plasma_protocol::Result<SessionPage>> {
        Box::pin(async move {
            let asc = matches!(query.order, Some(plasma_protocol::Order::Asc));
            let limit = query.limit.map(|n| n as usize);
            let archived = query.archived;
            let tree = query.tree;
            let value = self
                .0
                .blocking(move |r| {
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
                .await?;
            decode(value)
        })
    }

    fn create_session<'a>(
        &'a self,
        request: &'a SessionCreateRequest,
    ) -> BoxFuture<'a, plasma_protocol::Result<SessionInfo>> {
        Box::pin(async move {
            let directory = request
                .location
                .as_ref()
                .map(|l| l.directory.clone())
                .unwrap_or_else(|| self.0.opts.dir.clone());
            if !Path::new(&directory).is_absolute() || !Path::new(&directory).is_dir() {
                return Err(bad(&format!("{directory} is not an absolute directory")).into());
            }
            let id = self
                .0
                .k
                .create(NewSession {
                    directory,
                    model: request.model.as_ref().map(model_ref_slug),
                    agent: request.agent.clone(),
                    ..NewSession::default()
                })
                .await
                .map_err(ApiErr::from)?;
            decode(self.0.info(&id).await?)
        })
    }

    fn active_sessions(&self) -> BoxFuture<'_, plasma_protocol::Result<Vec<String>>> {
        Box::pin(async move {
            let active = self
                .0
                .blocking(|r| {
                    Ok(r.sessions()?
                        .val
                        .into_iter()
                        .filter(|s| s.status == "running")
                        .map(|s| s.id)
                        .collect::<Vec<_>>())
                })
                .await?;
            Ok(active)
        })
    }

    fn session<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<SessionInfo>> {
        Box::pin(async move { decode(self.0.info(session_id).await?) })
    }

    fn messages<'a>(
        &'a self,
        session_id: &'a str,
        query: &'a MessageListQuery,
    ) -> BoxFuture<'a, plasma_protocol::Result<MessagePage>> {
        Box::pin(async move {
            let asc = matches!(query.order, Some(plasma_protocol::Order::Asc));
            let limit = query.limit.unwrap_or(100) as usize;
            if limit == 0 {
                return Err(bad("limit must be at least 1").into());
            }
            let limit = limit.min(MAX_PAGE);
            let cursor = query.cursor.clone();
            let sid = session_id.to_owned();
            let value = self
                .0
                .blocking(move |r| {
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
                .await?;
            decode(value)
        })
    }

    fn prompt<'a>(
        &'a self,
        session_id: &'a str,
        request: &'a PromptRequest,
    ) -> BoxFuture<'a, plasma_protocol::Result<InboxUser>> {
        Box::pin(async move {
            let rid = request.id.clone().unwrap_or_else(|| id("inbox"));
            if request.id.is_some() {
                let suffix = format!(":{rid}");
                let owner = self
                    .0
                    .blocking(move |r| Ok(r.owner("prompt:", &suffix)?))
                    .await?;
                if owner.as_deref().is_some_and(|o| o != session_id) {
                    return Err(
                        ApiErr(409, format!("prompt id {rid} belongs to another session")).into(),
                    );
                }
            }
            let steer = !matches!(request.delivery, Some(plasma_protocol::InputIntent::Queue));
            let files = attachments(&request.files).await?;
            let adm = self
                .0
                .k
                .prompt_files(session_id, &rid, &request.text, files, steer)
                .await
                .map_err(ApiErr::from)?;
            let (text, created) = if adm == Admission::Duplicate {
                self.0.queued(session_id, &rid).await?
            } else {
                (request.text.clone(), events::now())
            };
            decode(json!({
                "id": rid,
                "sessionID": session_id,
                "time": { "created": created },
                "type": "user",
                "payload": { "text": text },
                "delivery": if adm == Admission::Started || steer { "steer" } else { "queue" },
            }))
        })
    }

    fn command<'a>(
        &'a self,
        session_id: &'a str,
        request: &'a CommandRequest,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            skills::run_command(&self.0, session_id, &request.name, &request.text).await?;
            Ok(())
        })
    }

    fn shell<'a>(
        &'a self,
        session_id: &'a str,
        command: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        self.user_shell(session_id, command, false)
    }

    fn user_shell<'a>(
        &'a self,
        session_id: &'a str,
        command: &'a str,
        background: bool,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            if command.trim().is_empty() {
                return Err(bad("command must be a nonempty string").into());
            }
            self.0
                .k
                .user_shell(session_id, command, background)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn switch_model<'a>(
        &'a self,
        session_id: &'a str,
        model: &'a ModelRef,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let m = model_ref_slug(model);
            self.0
                .k
                .set_model(session_id, &m)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn input<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Option<InputReceipt>>> {
        Box::pin(async move {
            let session = session_id.to_owned();
            let request = request_id.to_owned();
            let val = self
                .0
                .blocking(move |r| {
                    need(r, &session)?;
                    serde_json::to_value(r.input(&session, &request)?.val)
                        .map_err(|e| ApiErr(500, e.to_string()))
                })
                .await?;
            decode(val)
        })
    }

    fn interrupt<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<InterruptResponse>> {
        Box::pin(async move {
            self.0.session(session_id).await?;
            Ok(InterruptResponse {
                interrupted: self.0.k.interrupt(session_id),
            })
        })
    }

    fn permissions<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<PermissionRequest>>> {
        Box::pin(async move {
            decode(Value::Array(
                self.0.requests(session_id, "permission").await?,
            ))
        })
    }

    fn reply_permission<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
        reply: PermissionReply,
        message: Option<&'a str>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            if self.0.request(session_id, request_id).await?.is_none() {
                return Err(
                    missing(&format!("request {request_id} is not open in {session_id}")).into(),
                );
            }
            let r = match reply {
                PermissionReply::Always => {
                    reply_or_missing(
                        self.0
                            .k
                            .grant(request_id, false)
                            .await
                            .map_err(ApiErr::from)?,
                        request_id,
                    )?;
                    return Ok(());
                }
                PermissionReply::Once => Reply::Allow,
                PermissionReply::Reject => Reply::Deny(message.map(str::to_owned)),
            };
            reply_or_missing(self.0.k.reply(request_id, r), request_id)?;
            Ok(())
        })
    }

    fn reply_permission_project<'a>(
        &'a self,
        session_id: &'a str,
        request_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            if self.0.request(session_id, request_id).await?.is_none() {
                return Err(
                    missing(&format!("request {request_id} is not open in {session_id}")).into(),
                );
            }
            reply_or_missing(
                self.0
                    .k
                    .grant(request_id, true)
                    .await
                    .map_err(ApiErr::from)?,
                request_id,
            )?;
            Ok(())
        })
    }

    fn forms<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<FormInfo>>> {
        Box::pin(
            async move { decode(Value::Array(self.0.requests(session_id, "question").await?)) },
        )
    }

    fn reply_form<'a>(
        &'a self,
        session_id: &'a str,
        form_id: &'a str,
        answer: FormAnswer,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let asked = self.0.k.question(form_id).await.map_err(ApiErr::from)?;
            if asked.question.session_id != session_id {
                return Err(missing(&format!("no open form {form_id}")).into());
            }
            let ans = serde_json::to_value(answer).unwrap_or(Value::Null);
            self.0
                .k
                .answer_question(form_id, &ans)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn cancel_form<'a>(
        &'a self,
        session_id: &'a str,
        form_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let asked = self.0.k.question(form_id).await.map_err(ApiErr::from)?;
            if asked.question.session_id != session_id {
                return Err(missing(&format!("no open form {form_id}")).into());
            }
            self.0
                .k
                .dismiss_question(form_id)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn questions(&self) -> BoxFuture<'_, plasma_protocol::Result<Vec<FormInfo>>> {
        Box::pin(async move {
            let data: Vec<Value> = self
                .0
                .k
                .questions()
                .await
                .map_err(ApiErr::from)?
                .iter()
                .map(view::question)
                .collect();
            decode(Value::Array(data))
        })
    }

    fn reply_question<'a>(
        &'a self,
        question_id: &'a str,
        answer: FormAnswer,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let ans = serde_json::to_value(answer).unwrap_or(Value::Null);
            self.0
                .k
                .answer_question(question_id, &ans)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn cancel_question<'a>(
        &'a self,
        question_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0
                .k
                .dismiss_question(question_id)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn commands<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<CommandInfo>>> {
        Box::pin(async move { Ok(skills::commands(&self.0, &dir_of(&self.0, location)).await) })
    }

    fn models<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<ModelInfo>>> {
        Box::pin(async move { decode(Value::Array(models(&self.0).await)) })
    }

    fn aclp<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<AclpInfo>>> {
        Box::pin(async move {
            decode_data(
                aclp::handle(
                    &self.0,
                    "aclp.server.list",
                    &[],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn aclp_set<'a>(
        &'a self,
        name: &'a str,
        enabled: bool,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<AclpInfo>> {
        Box::pin(async move {
            decode_data(
                aclp::handle(
                    &self.0,
                    if enabled {
                        "aclp.server.enable"
                    } else {
                        "aclp.server.disable"
                    },
                    &[name],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn aclp_test<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<AclpProbe>> {
        Box::pin(async move {
            decode_data(
                aclp::handle(
                    &self.0,
                    "aclp.server.test",
                    &[name],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn aclp_add<'a>(
        &'a self,
        draft: &'a AclpDraft,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<AclpInfo>> {
        Box::pin(async move {
            let body = serde_json::to_value(draft).unwrap_or(Value::Null);
            decode_data(
                aclp::handle(
                    &self.0,
                    "aclp.server.add",
                    &[],
                    &dir_of(&self.0, location),
                    &body,
                )
                .await?,
            )
        })
    }

    fn aclp_remove<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            aclp::handle(
                &self.0,
                "aclp.server.remove",
                &[name],
                &dir_of(&self.0, location),
                &Value::Null,
            )
            .await?;
            Ok(())
        })
    }

    fn mcp_config<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<McpConfig>> {
        Box::pin(async move {
            decode_data(
                mcp::handle(
                    &self.0,
                    "mcp.server.get",
                    &[name],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn mcp_set<'a>(
        &'a self,
        name: &'a str,
        draft: &'a McpDraft,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<McpSaved>> {
        Box::pin(async move {
            let body = serde_json::to_value(draft).unwrap_or(Value::Null);
            decode_data(
                mcp::handle(
                    &self.0,
                    "mcp.server.set",
                    &[name],
                    &dir_of(&self.0, location),
                    &body,
                )
                .await?,
            )
        })
    }

    fn mcp_remove<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            mcp::handle(
                &self.0,
                "mcp.server.remove",
                &[name],
                &dir_of(&self.0, location),
                &Value::Null,
            )
            .await?;
            Ok(())
        })
    }

    fn mcp_login<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<McpLogin>> {
        Box::pin(async move {
            decode_data(
                mcp::handle(
                    &self.0,
                    "mcp.server.login",
                    &[name],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn mcp_logout<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            mcp::handle(
                &self.0,
                "mcp.server.logout",
                &[name],
                &dir_of(&self.0, location),
                &Value::Null,
            )
            .await?;
            Ok(())
        })
    }

    fn mcp_candidates<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<McpCandidate>>> {
        Box::pin(async move {
            decode_data(
                mcp::handle(
                    &self.0,
                    "mcp.import.list",
                    &[],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn mcp_import<'a>(
        &'a self,
        ids: &'a [String],
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<McpImported>>> {
        Box::pin(async move {
            let body = json!({ "ids": ids });
            decode_data(
                mcp::handle(
                    &self.0,
                    "mcp.import.run",
                    &[],
                    &dir_of(&self.0, location),
                    &body,
                )
                .await?,
            )
        })
    }

    fn agents<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<AgentInfo>>> {
        Box::pin(async move {
            let d = dir_of(&self.0, location);
            let data: Vec<Value> = self
                .0
                .k
                .agent_defs(Path::new(&d))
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
            decode(Value::Array(data))
        })
    }

    fn tasks<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<TaskInfo>>> {
        Box::pin(async move {
            self.0.session(session_id).await?;
            let tasks = self.0.k.tasks(session_id).await.map_err(ApiErr::from)?;
            let data = self
                .0
                .blocking(move |r| {
                    tasks
                        .iter()
                        .map(|t| task_row(r, t))
                        .collect::<Result<Vec<_>, _>>()
                })
                .await?;
            decode(Value::Array(data))
        })
    }

    fn task<'a>(&'a self, task_id: &'a str) -> BoxFuture<'a, plasma_protocol::Result<TaskInfo>> {
        Box::pin(async move {
            let t = self.0.find_task(task_id).await?;
            decode(self.0.task(t).await?)
        })
    }

    fn cancel_task<'a>(
        &'a self,
        task_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<TaskInfo>> {
        Box::pin(async move {
            let t = self.0.find_task(task_id).await?;
            self.0.k.cancel_task(&t.id);
            decode(self.0.task(t).await?)
        })
    }

    fn restart_task<'a>(
        &'a self,
        task_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<TaskInfo>> {
        Box::pin(async move {
            let t = self.0.k.restart_task(task_id).await.map_err(ApiErr::from)?;
            decode(self.0.task(t).await?)
        })
    }

    fn find_files<'a>(
        &'a self,
        query: &'a str,
        limit: u32,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<LocationList<FileEntry>>> {
        Box::pin(async move {
            let d = dir_of(&self.0, location);
            let data = find(
                d.clone().into(),
                query.to_owned(),
                limit as usize,
                plasma_tools::home(),
            )
            .await;
            decode(json!({ "location": { "directory": d }, "data": data }))
        })
    }

    fn vcs_status<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<VcsFileStatus>>> {
        Box::pin(async move { decode(Value::Array(vcs_status(&dir_of(&self.0, location)).await)) })
    }

    fn update_session<'a>(
        &'a self,
        session_id: &'a str,
        update: &'a SessionUpdate,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            if let Some(t) = &update.title {
                self.0
                    .k
                    .set_title(session_id, t)
                    .await
                    .map_err(ApiErr::from)?;
            }
            if let Some(m) = update.metadata.as_ref().filter(|m| m.is_object()) {
                self.0
                    .k
                    .set_metadata(session_id, m.clone())
                    .await
                    .map_err(ApiErr::from)?;
            }
            Ok(())
        })
    }

    fn move_session<'a>(
        &'a self,
        session_id: &'a str,
        directory: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0
                .k
                .move_to(session_id, directory)
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn synthetic<'a>(
        &'a self,
        session_id: &'a str,
        request: &'a SyntheticRequest,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let rid = id("inbox");
            self.0
                .k
                .synthetic(
                    session_id,
                    &rid,
                    &request.text,
                    request.description.clone(),
                    request.metadata.clone(),
                    true,
                )
                .await
                .map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn compact<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0.k.compact(session_id).await.map_err(ApiErr::from)?;
            Ok(())
        })
    }

    fn retry<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<RetryResponse>> {
        Box::pin(async move {
            if !self.0.k.retry_now(session_id) {
                self.0.k.retry(session_id).await.map_err(ApiErr::from)?;
            }
            Ok(RetryResponse { retried: true })
        })
    }

    fn cancel_inbox<'a>(
        &'a self,
        session_id: &'a str,
        inbox_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            if self
                .0
                .k
                .cancel_queued(session_id, inbox_id)
                .await
                .map_err(ApiErr::from)?
            {
                return Ok(());
            }
            Err(missing(&format!("prompt {inbox_id} is not queued")).into())
        })
    }

    fn wait_idle<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0.session(session_id).await?;
            while self.0.k.running(session_id) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            Ok(())
        })
    }

    fn skills<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<SkillInfo>>> {
        Box::pin(async move { Ok(skills::list(&self.0, &dir_of(&self.0, location)).await) })
    }

    fn skill_settings(&self) -> BoxFuture<'_, plasma_protocol::Result<SkillSettings>> {
        Box::pin(async move { Ok(skills::settings(self.0.k.skill_settings())) })
    }

    fn set_skill_settings<'a>(
        &'a self,
        patch: &'a SkillSettingsPatch,
    ) -> BoxFuture<'a, plasma_protocol::Result<SkillSettings>> {
        Box::pin(async move { Ok(skills::set_settings(&self.0, patch)?) })
    }

    fn set_compaction_at(
        &self,
        at: u8,
    ) -> BoxFuture<'_, plasma_protocol::Result<CompactionSettings>> {
        Box::pin(async move {
            let b =
                plasma_kernel::Buffer::at(&format!("{at}%")).map_err(|e| bad(&e.to_string()))?;
            if let Some(file) = &self.0.opts.config {
                plasma_kernel::skills::persist(file, "compaction", "at", &format!("\"{at}%\""))
                    .map_err(|e| ApiErr(500, e))?;
            }
            self.0.k.set_compaction_buffer(b);
            Ok(CompactionSettings { at })
        })
    }

    fn mcp_servers<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<McpServer>>> {
        Box::pin(async move {
            decode_data(
                mcp::handle(
                    &self.0,
                    "mcp.list",
                    &[],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn mcp_connect<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        server: &'a str,
        connect: bool,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            mcp::handle(
                &self.0,
                if connect {
                    "experimental.mcp.connect"
                } else {
                    "experimental.mcp.disconnect"
                },
                &[server],
                &dir_of(&self.0, location),
                &Value::Null,
            )
            .await?;
            Ok(())
        })
    }

    fn integrations<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<IntegrationInfo>>> {
        Box::pin(async move {
            decode_data(
                login::handle(
                    &self.0,
                    "integration.list",
                    &[],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn connect_key<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            login::handle(
                &self.0,
                "integration.connect.key",
                &[integration],
                &dir_of(&self.0, location),
                &json!({ "key": key }),
            )
            .await?;
            Ok(())
        })
    }

    fn providers<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<ProviderInfo>>> {
        Box::pin(async move {
            decode_data(
                providers::handle(
                    &self.0,
                    "provider.list",
                    &[],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn provider<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        provider: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<ProviderInfo>> {
        Box::pin(async move {
            decode_data(
                providers::handle(
                    &self.0,
                    "provider.get",
                    &[provider],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn create_provider<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        provider: &'a str,
        body: &'a ProviderPatch,
    ) -> BoxFuture<'a, plasma_protocol::Result<ProviderInfo>> {
        Box::pin(async move {
            let body = serde_json::to_value(body).unwrap_or(Value::Null);
            decode_data(
                providers::handle(
                    &self.0,
                    "provider.create",
                    &[provider],
                    &dir_of(&self.0, location),
                    &body,
                )
                .await?,
            )
        })
    }

    fn update_provider<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        provider: &'a str,
        body: &'a ProviderPatch,
    ) -> BoxFuture<'a, plasma_protocol::Result<ProviderInfo>> {
        Box::pin(async move {
            let body = serde_json::to_value(body).unwrap_or(Value::Null);
            decode_data(
                providers::handle(
                    &self.0,
                    "provider.update",
                    &[provider],
                    &dir_of(&self.0, location),
                    &body,
                )
                .await?,
            )
        })
    }

    fn delete_provider<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        provider: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            providers::handle(
                &self.0,
                "provider.delete",
                &[provider],
                &dir_of(&self.0, location),
                &Value::Null,
            )
            .await?;
            Ok(())
        })
    }

    fn connect_custom<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        base_url: &'a str,
        key: Option<&'a str>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            login::handle(
                &self.0,
                "integration.custom.connect",
                &[integration],
                &dir_of(&self.0, location),
                &json!({ "baseURL": base_url, "key": key }),
            )
            .await?;
            Ok(())
        })
    }

    fn connect_oauth<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        method: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<OAuthAttempt>> {
        Box::pin(async move {
            decode_data(
                login::handle(
                    &self.0,
                    "integration.oauth.connect",
                    &[integration],
                    &dir_of(&self.0, location),
                    &json!({ "methodID": method }),
                )
                .await?,
            )
        })
    }

    fn oauth_status<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        attempt: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<AttemptStatus>> {
        Box::pin(async move {
            decode_data(
                login::handle(
                    &self.0,
                    "integration.oauth.status",
                    &[integration, attempt],
                    &dir_of(&self.0, location),
                    &Value::Null,
                )
                .await?,
            )
        })
    }

    fn complete_oauth<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
        integration: &'a str,
        attempt: &'a str,
        code: Option<&'a str>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            login::handle(
                &self.0,
                "integration.oauth.complete",
                &[integration, attempt],
                &dir_of(&self.0, location),
                &json!({ "code": code }),
            )
            .await?;
            Ok(())
        })
    }

    fn context_breakdown<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<ContextBreakdown>> {
        Box::pin(async move {
            let ctx = self.0.k.context(session_id).await.map_err(ApiErr::from)?;
            decode(serde_json::to_value(ctx).unwrap_or(Value::Null))
        })
    }

    fn session_tools<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<ToolsInfo>> {
        Box::pin(async move {
            let tools = self
                .0
                .k
                .inspect_tools(session_id)
                .await
                .map_err(ApiErr::from)?;
            decode(serde_json::to_value(tools).unwrap_or(Value::Null))
        })
    }

    fn session_diff<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<FileDiff>>> {
        Box::pin(async move {
            let d = self.0.session(session_id).await?.directory;
            decode(Value::Array(vcs_status(&d).await))
        })
    }
}

fn reply_or_missing(ok: bool, rid: &str) -> Result<(), ApiErr> {
    if ok {
        return Ok(());
    }
    Err(missing(&format!("request {rid} is not open")))
}

impl App {
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Reader) -> Result<T, ApiErr> + Send + 'static,
    ) -> Result<T, ApiErr> {
        let r = self.k.reader().await?;
        tokio::task::spawn_blocking(move || f(&r))
            .await
            .map_err(|e| ApiErr(500, e.to_string()))?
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

fn is_archived(s: &plasma_store::Session) -> bool {
    s.metadata
        .as_ref()
        .and_then(|m| m.get("archived"))
        .and_then(Value::as_bool)
        == Some(true)
}

async fn attachments(files: &[PromptFile]) -> Result<Vec<Attachment>, ApiErr> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    for f in files {
        let path = decode_pct(
            f.uri
                .strip_prefix("file://")
                .ok_or_else(|| bad(&format!("unsupported attachment {}", f.uri)))?,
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

fn decode_pct(s: &str) -> String {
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

    use super::find;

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
}
