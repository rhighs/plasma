mod events;
mod login;
mod mcp;
mod providers;
mod skills;
#[doc(hidden)]
pub mod view;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use crate::{Admission, Attachment, Kernel, NewSession};
use plasma_protocol::client::{
    Backend, BoxFuture, CommandRequest, MessageListQuery, PromptFile, PromptRequest,
    SessionCreateRequest, SessionListQuery, SessionUpdate,
};
use plasma_protocol::{
    AgentInfo, AttemptStatus, Client, CommandInfo, CompactionSettings, ConfigEntry,
    Error as ProtocolError, EventClient, FileDiff, FileEntry, FormAnswer, FormInfo, InboxUser,
    InputReceipt, IntegrationInfo, InterruptResponse, LocationInfo, LocationList, LocationQuery,
    McpCandidate, McpConfig, McpDraft, McpImported, McpLogin, McpSaved, McpServer, MessagePage,
    ModelInfo, ModelRef, ModelSelection, ModelSelectionUpdate, OAuthAttempt, ResourceSettings,
    ResourceSettingsPatch, ResourceStatus, RetryResponse, SessionInfo, SessionPage, SkillInfo,
    SkillSettings, SkillSettingsPatch, TaskInfo, VcsInfo,
};
use plasma_provider::{Listed, Provider};
use plasma_store::Reader;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

const ATTACHMENT_CAP: u64 = 256 * 1024;
const MAX_PAGE: usize = 100_000;

#[derive(Debug, Clone)]
pub struct Opts {
    pub dir: String,
    pub model: Option<String>,
    pub config: Option<PathBuf>,
    pub oauth: plasma_provider::OAuth,
}

#[derive(Clone)]
pub struct Local(Arc<App>);

struct App {
    k: Kernel,
    opts: Opts,
    anthropic_oauth: plasma_provider::OAuth,
    login: Mutex<Option<login::Attempt>>,
    provider_lock: Mutex<()>,
}

impl Local {
    pub fn new(kernel: Kernel, opts: Opts) -> Self {
        Self::with_anthropic_oauth(kernel, opts, plasma_provider::OAuth::anthropic())
    }

    pub fn with_anthropic_oauth(
        kernel: Kernel,
        mut opts: Opts,
        anthropic_oauth: plasma_provider::OAuth,
    ) -> Self {
        if let Some(stage) = kernel.sandbox_directory() {
            opts.dir = stage.to_string_lossy().into_owned();
            opts.config = None;
        } else {
            let (k, dir) = (kernel.clone(), opts.dir.clone());
            tokio::task::spawn_blocking(move || k.skills(Path::new(&dir)));
        }
        Self(Arc::new(App {
            k: kernel,
            opts,
            anthropic_oauth,
            login: Mutex::new(None),
            provider_lock: Mutex::new(()),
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

struct LocalErr(ProtocolError);

impl From<LocalErr> for ProtocolError {
    fn from(LocalErr(err): LocalErr) -> Self {
        err
    }
}

impl From<crate::Error> for LocalErr {
    fn from(e: crate::Error) -> Self {
        Self(kernel_err(e))
    }
}

impl From<plasma_store::Error> for LocalErr {
    fn from(e: plasma_store::Error) -> Self {
        Self(ProtocolError::Retryable(e.to_string()))
    }
}

impl From<ProtocolError> for LocalErr {
    fn from(e: ProtocolError) -> Self {
        Self(e)
    }
}

fn kernel_err(e: crate::Error) -> ProtocolError {
    use crate::Error as E;
    match &e {
        E::UnknownSession(_) | E::UnknownCommand(_) | E::UnknownQuestion(_) => {
            ProtocolError::NotFound(e.to_string())
        }
        E::NoModel(_) | E::Invalid(_) | E::Agent(_) => ProtocolError::Rejected {
            status: 400,
            message: e.to_string(),
        },
        E::QueueFull(_) | E::Busy(_) | E::QuestionClosed(_) => {
            ProtocolError::Conflict(e.to_string())
        }
        E::Stopped
        | E::Unavailable(_)
        | E::Store(_)
        | E::Provider(_)
        | E::Config(_)
        | E::ShellStart(_) => ProtocolError::Retryable(e.to_string()),
    }
}

fn bad_request(msg: &str) -> ProtocolError {
    ProtocolError::Rejected {
        status: 400,
        message: msg.to_owned(),
    }
}

fn not_found(msg: &str) -> ProtocolError {
    ProtocolError::NotFound(msg.to_owned())
}

fn dir_of(app: &App, location: Option<&LocationQuery>) -> String {
    if app.k.sandbox_directory().is_some() {
        return app.opts.dir.clone();
    }
    location
        .and_then(LocationQuery::get)
        .unwrap_or(&app.opts.dir)
        .to_owned()
}

fn decode<T: DeserializeOwned>(value: Value) -> Result<T, ProtocolError> {
    serde_json::from_value(value)
        .map_err(|e| ProtocolError::Malformed(format!("invalid local result: {e}")))
}

fn model_ref_slug(m: &ModelRef) -> String {
    match &m.variant {
        Some(v) => format!("{}/{}#{v}", m.provider_id, m.id),
        None => format!("{}/{}", m.provider_id, m.id),
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.k.set_monitor_session(None);
    }
}

impl Backend for Local {
    fn set_monitor_session(&self, sid: Option<&str>) {
        self.0.k.set_monitor_session(sid);
    }

    fn model_selection(&self) -> BoxFuture<'_, plasma_protocol::Result<ModelSelection>> {
        Box::pin(async move {
            let (revision, model) = self.0.k.model_selection().map_err(kernel_err)?;
            decode(json!({ "revision": revision, "model": model.as_deref().map(view::model_ref) }))
        })
    }

    fn select_model<'a>(
        &'a self,
        update: &'a ModelSelectionUpdate,
    ) -> BoxFuture<'a, plasma_protocol::Result<ModelSelection>> {
        Box::pin(async move {
            if update.model.is_none() && update.effort.is_none() {
                return Err(bad_request("a model or effort is required"));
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
                .map_err(kernel_err)?;
            decode(json!({ "revision": revision, "model": model.as_deref().map(view::model_ref) }))
        })
    }

    fn config<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<ConfigEntry>>> {
        Box::pin(async move {
            let compaction = match self.0.k.compaction_buffer() {
                crate::Buffer::Tokens(n) => json!({ "buffer": n }),
                crate::Buffer::Percent(p) => json!({ "buffer_percent": p }),
                crate::Buffer::At(p) => json!({ "at": p }),
            };
            let resources = self.0.k.resource_settings(self.0.opts.config.is_some());
            decode(json!([{
                "type": "document",
                "path": self.0.opts.config,
                "info": {
                    "model": self.0.opts.model,
                    "compaction": compaction,
                    "resources": resources,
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
            self.0.k.require_host("host Git").map_err(kernel_err)?;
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

    fn sessions<'a>(
        &'a self,
        query: &'a SessionListQuery,
    ) -> BoxFuture<'a, plasma_protocol::Result<SessionPage>> {
        Box::pin(async move {
            let asc = matches!(query.order, Some(plasma_protocol::Order::Asc));
            let usage_limit = query.usage_limit.map_or(usize::MAX, |n| n as usize);
            let limit = query.limit.map(|n| n as usize);
            let archived = query.archived;
            let tree = query.tree;
            let directory = query.directory.clone();
            let value = self
                .0
                .blocking(move |r| {
                    let mut all = r.sessions()?.val;
                    if let Some(dir) = directory {
                        all.retain(|s| s.directory == dir);
                    }
                    all.retain(|s| tree || s.parent_id.is_none());
                    all.retain(|s| archived || !is_archived(s));
                    all.sort_by_key(|s| std::cmp::Reverse(s.updated));
                    if asc {
                        all.reverse();
                    }
                    let limit = limit.unwrap_or(all.len());
                    let mut resumed = HashMap::new();
                    if tree {
                        for task in crate::attached_tasks(r)? {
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
                    .enumerate()
                    .map(|(index, s)| {
                        let totals = if index < usage_limit {
                            view::totals(&r.aggregate_of(&s.id, &view::USAGE_KINDS)?)
                        } else {
                            Default::default()
                        };
                        let mut row = view::session(s, &totals);
                        if index >= usage_limit {
                            row["usageOmitted"] = json!(true);
                        }
                        if let Some(parent) = resumed.get(&s.id) {
                            row["resumedParentID"] = json!(parent);
                        }
                        Ok(row)
                    })
                    .collect::<Result<_, LocalErr>>()?;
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
            if let Some(staging) = self.0.k.sandbox_directory()
                && Path::new(&directory) != staging
            {
                return Err(bad_request(
                    "sandbox session requires its private staging directory",
                ));
            }
            if !Path::new(&directory).is_absolute() || !Path::new(&directory).is_dir() {
                return Err(bad_request(&format!(
                    "{directory} is not an absolute directory"
                )));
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
                .map_err(kernel_err)?;
            decode(self.0.info(&id).await?)
        })
    }

    fn active_sessions(&self) -> BoxFuture<'_, plasma_protocol::Result<Vec<String>>> {
        Box::pin(async move {
            let mut active = self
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
            for sid in self.0.k.active_note_sessions() {
                if !active.contains(&sid) {
                    active.push(sid);
                }
            }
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
                return Err(bad_request("limit must be at least 1"));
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
                        bad_request(&format!(
                            "unknown cursor {}",
                            cursor.as_deref().unwrap_or_default()
                        ))
                    })?;
                    view::hydrate_reasoning_ordinals(r, &mut page.messages, snapshot.at)?;
                    if page.events.iter().any(|e| {
                        e.kind == crate::kind::STEP_FAILED
                            && e.data.get("message_id").and_then(Value::as_str).is_none()
                    }) {
                        page.events.extend(r.aggregate_of(
                            &sid,
                            &[crate::kind::MESSAGE_CREATED, crate::kind::SESSION_COMPACTED],
                        )?);
                    }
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
                    .blocking(move |r| {
                        Ok(r.owner_of_kind(crate::kind::PROMPT_QUEUED, "prompt:", &suffix)?)
                    })
                    .await?;
                if owner.as_deref().is_some_and(|o| o != session_id) {
                    return Err(ProtocolError::Conflict(format!(
                        "prompt id {rid} belongs to another session"
                    )));
                }
            }
            let steer = !matches!(request.delivery, Some(plasma_protocol::InputIntent::Queue));
            if self.0.k.sandbox_directory().is_some() && !request.files.is_empty() {
                return Err(bad_request(
                    "host file attachments disabled in Docker sandbox",
                ));
            }
            let files = attachments(&request.files).await?;
            let adm = self
                .0
                .k
                .prompt_files(session_id, &rid, &request.text, files, steer)
                .await
                .map_err(kernel_err)?;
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
                return Err(bad_request("command must be a nonempty string"));
            }
            self.0
                .k
                .user_shell(session_id, command, background)
                .await
                .map_err(kernel_err)
        })
    }

    fn switch_model<'a>(
        &'a self,
        session_id: &'a str,
        model: &'a ModelRef,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let m = model_ref_slug(model);
            self.0.k.set_model(session_id, &m).await.map_err(kernel_err)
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
                        .map_err(|e| ProtocolError::Retryable(e.to_string()).into())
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

    fn forms<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<FormInfo>>> {
        Box::pin(async move {
            let qs = self
                .0
                .k
                .questions_for(session_id)
                .await
                .map_err(kernel_err)?;
            let forms = qs
                .into_iter()
                .map(|a| {
                    let q = &a.question;
                    view::form(
                        &q.session_id,
                        &json!({
                            "request_id": q.id,
                            "questions": q.questions,
                            "blocking": q.blocking,
                        }),
                        q.asked,
                    )
                })
                .collect();
            decode(Value::Array(forms))
        })
    }

    fn reply_form<'a>(
        &'a self,
        session_id: &'a str,
        form_id: &'a str,
        answer: FormAnswer,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let asked = self.0.k.question(form_id).await.map_err(kernel_err)?;
            if asked.question.session_id != session_id {
                return Err(not_found(&format!("no open form {form_id}")));
            }
            let ans = serde_json::to_value(answer).unwrap_or(Value::Null);
            self.0
                .k
                .answer_question(form_id, &ans)
                .await
                .map_err(kernel_err)
        })
    }

    fn cancel_form<'a>(
        &'a self,
        session_id: &'a str,
        form_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            let asked = self.0.k.question(form_id).await.map_err(kernel_err)?;
            if asked.question.session_id != session_id {
                return Err(not_found(&format!("no open form {form_id}")));
            }
            self.0.k.dismiss_question(form_id).await.map_err(kernel_err)
        })
    }

    fn questions(&self) -> BoxFuture<'_, plasma_protocol::Result<Vec<FormInfo>>> {
        Box::pin(async move {
            let data: Vec<Value> = self
                .0
                .k
                .questions()
                .await
                .map_err(kernel_err)?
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
                .map_err(kernel_err)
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
                .map_err(kernel_err)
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

    fn mcp_config<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<McpConfig>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::get(name, &dir_of(&self.0, location))
        })
    }

    fn mcp_set<'a>(
        &'a self,
        name: &'a str,
        draft: &'a McpDraft,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<McpSaved>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::set(&self.0, name, draft, &dir_of(&self.0, location)).await
        })
    }

    fn mcp_remove<'a>(
        &'a self,
        name: &'a str,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::remove(&self.0, name, &dir_of(&self.0, location)).await
        })
    }

    fn mcp_login<'a>(
        &'a self,
        name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<McpLogin>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::login(&self.0, name).await
        })
    }

    fn mcp_logout<'a>(
        &'a self,
        name: &'a str,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::logout(&self.0, name).await
        })
    }

    fn mcp_candidates<'a>(
        &'a self,
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<McpCandidate>>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::candidates(&dir_of(&self.0, location))
        })
    }

    fn mcp_import<'a>(
        &'a self,
        ids: &'a [String],
        location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<McpImported>>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::import(&self.0, ids, &dir_of(&self.0, location)).await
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
            let tasks = self.0.k.tasks(session_id).await.map_err(kernel_err)?;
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
            let t = self.0.k.restart_task(task_id).await.map_err(kernel_err)?;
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
            self.0
                .k
                .require_host("host file search")
                .map_err(kernel_err)?;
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
                    .map_err(kernel_err)?;
            }
            if let Some(m) = update.metadata.as_ref().filter(|m| m.is_object()) {
                self.0
                    .k
                    .set_metadata(session_id, m.clone())
                    .await
                    .map_err(kernel_err)?;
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
                .map_err(kernel_err)?;
            Ok(())
        })
    }

    fn compact<'a>(&'a self, session_id: &'a str) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0.k.compact(session_id).await.map_err(kernel_err)?;
            Ok(())
        })
    }

    fn retry<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<RetryResponse>> {
        Box::pin(async move {
            if !self.0.k.retry_now(session_id) {
                self.0.k.retry(session_id).await.map_err(kernel_err)?;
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
                .map_err(kernel_err)?
            {
                return Ok(());
            }
            Err(not_found(&format!("prompt {inbox_id} is not queued")))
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
        Box::pin(async move {
            self.0
                .k
                .require_host("skill settings")
                .map_err(kernel_err)?;
            skills::set_settings(&self.0, patch)
        })
    }

    fn set_compaction_at(
        &self,
        at: u8,
    ) -> BoxFuture<'_, plasma_protocol::Result<CompactionSettings>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("settings changes")
                .map_err(kernel_err)?;
            let b =
                crate::Buffer::at(&format!("{at}%")).map_err(|e| bad_request(&e.to_string()))?;
            if let Some(file) = &self.0.opts.config {
                crate::config_edit::persist(file, "compaction", "at", &format!("\"{at}%\""))
                    .map_err(ProtocolError::Retryable)?;
            }
            self.0.k.set_compaction_buffer(b);
            Ok(CompactionSettings { at })
        })
    }

    fn resource_status(&self) -> BoxFuture<'_, plasma_protocol::Result<ResourceStatus>> {
        Box::pin(async move { Ok(self.0.k.resource_status()) })
    }

    fn set_resource_settings<'a>(
        &'a self,
        patch: &'a ResourceSettingsPatch,
    ) -> BoxFuture<'a, plasma_protocol::Result<ResourceSettings>> {
        Box::pin(async move {
            let env = self.0.k.governor().environment();
            let mut next = self.0.k.resource_config();
            let memory = patch
                .memory
                .as_deref()
                .map(str::parse::<crate::MemBudget>)
                .transpose()
                .map_err(|e| bad_request(&e.to_string()))?;
            let cpu = patch
                .cpu
                .as_deref()
                .map(str::parse::<crate::CpuBudget>)
                .transpose()
                .map_err(|e| bad_request(&e.to_string()))?;
            if let Some(enabled) = patch.enabled {
                next.enabled = enabled;
            }
            if let Some(mem) = memory {
                next.budget_mut(env).memory = mem;
            }
            if let Some(cpu) = cpu {
                next.budget_mut(env).cpu = cpu;
            }
            let persisted = if let Some(file) = &self.0.opts.config {
                let table = format!("resources.{}", env.as_str());
                let clear_flat = env == crate::Environment::Host;
                crate::config_edit::edit_file(file, |mut text| {
                    if let Some(enabled) = patch.enabled {
                        text = crate::config_edit::assign(
                            &text,
                            "resources",
                            "enabled",
                            &enabled.to_string(),
                            &[],
                        )?;
                    }
                    if let Some(mem) = memory {
                        text = crate::config_edit::assign(
                            &text,
                            &table,
                            "memory",
                            &mem.toml_literal(),
                            &[],
                        )?;
                        if clear_flat {
                            text = crate::config_edit::unset(&text, "resources", "memory", &[])?;
                        }
                    }
                    if let Some(cpu) = cpu {
                        text = crate::config_edit::assign(
                            &text,
                            &table,
                            "cpu",
                            &cpu.toml_literal(),
                            &[],
                        )?;
                        if clear_flat {
                            text = crate::config_edit::unset(&text, "resources", "cpu", &[])?;
                        }
                    }
                    Ok(text)
                })
                .map_err(ProtocolError::Retryable)?;
                true
            } else {
                false
            };
            self.0.k.set_resource_config(next);
            if env == crate::Environment::Sandbox
                && next.enabled
                && let Some(runner) = self.0.k.sandbox_runner()
            {
                let env_cap = self.0.k.governor().env_capacity();
                let limits = next.sandbox_container_limits_for(env_cap);
                let daemon_cap = Some(plasma_tools::docker::DaemonCapacity {
                    total_mem_bytes: env_cap.total_mem_bytes,
                    total_cpus: env_cap.total_cpus,
                });
                let _ = tokio::task::spawn_blocking(move || {
                    if let Err(err) = runner.update_limits(limits, daemon_cap) {
                        log::warn!("sandbox resource update skipped: {err}");
                    }
                })
                .await;
            }
            Ok(self.0.k.resource_settings(persisted))
        })
    }

    fn mcp_servers<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<McpServer>>> {
        Box::pin(async move { Ok(mcp::list(&self.0)) })
    }

    fn mcp_connect<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        server: &'a str,
        connect: bool,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0.k.require_host("MCP").map_err(kernel_err)?;
            mcp::set_connected(&self.0, server, connect).await
        })
    }

    fn integrations<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<IntegrationInfo>>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("provider setup")
                .map_err(kernel_err)?;
            Ok(login::list(&self.0))
        })
    }

    fn connect_key<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        integration: &'a str,
        key: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("provider setup")
                .map_err(kernel_err)?;
            login::connect_key(&self.0, integration, key)
        })
    }

    fn connect_custom<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        integration: &'a str,
        base_url: &'a str,
        key: Option<&'a str>,
        wire: Option<&'a str>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("provider setup")
                .map_err(kernel_err)?;
            login::connect_custom(&self.0, integration, base_url, key, wire)
        })
    }

    fn connect_oauth<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        integration: &'a str,
        method: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<OAuthAttempt>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("provider setup")
                .map_err(kernel_err)?;
            login::connect_oauth(&self.0, integration, method)
        })
    }

    fn oauth_status<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        integration: &'a str,
        attempt: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<AttemptStatus>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("provider setup")
                .map_err(kernel_err)?;
            login::oauth_status(&self.0, integration, attempt)
        })
    }

    fn complete_oauth<'a>(
        &'a self,
        _location: Option<&'a LocationQuery>,
        integration: &'a str,
        attempt: &'a str,
        code: Option<&'a str>,
    ) -> BoxFuture<'a, plasma_protocol::Result<()>> {
        Box::pin(async move {
            self.0
                .k
                .require_host("provider setup")
                .map_err(kernel_err)?;
            login::complete_oauth(&self.0, integration, attempt, code).await
        })
    }

    fn session_diff<'a>(
        &'a self,
        session_id: &'a str,
    ) -> BoxFuture<'a, plasma_protocol::Result<Vec<FileDiff>>> {
        Box::pin(async move {
            self.0.k.require_host("host Git").map_err(kernel_err)?;
            let d = self.0.session(session_id).await?.directory;
            decode(Value::Array(vcs_status(&d).await))
        })
    }
}

impl App {
    async fn blocking<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Reader) -> Result<T, LocalErr> + Send + 'static,
    ) -> plasma_protocol::Result<T> {
        let r = self.k.reader().await.map_err(kernel_err)?;
        tokio::task::spawn_blocking(move || f(&r))
            .await
            .map_err(|e| ProtocolError::Retryable(e.to_string()))?
            .map_err(ProtocolError::from)
    }

    async fn info(&self, sid: &str) -> plasma_protocol::Result<Value> {
        let sid = sid.to_owned();
        self.blocking(move |r| {
            let s = need(r, &sid)?;
            let mut row = view::session(
                &s,
                &view::totals(&r.aggregate_of(&sid, &view::USAGE_KINDS)?),
            );
            let root = crate::board::tree_root_in(r, &sid)?;
            let todos = crate::todo::items(&r.aggregate_of(&root, &[crate::kind::TODO_UPDATED])?);
            if !todos.is_empty() {
                row["todos"] = json!(todos);
            }
            Ok(row)
        })
        .await
    }

    async fn task(&self, t: crate::Task) -> plasma_protocol::Result<Value> {
        self.blocking(move |r| task_row(r, &t)).await
    }

    async fn find_task(&self, id: &str) -> plasma_protocol::Result<crate::Task> {
        self.k
            .task(id)
            .await
            .map_err(kernel_err)?
            .ok_or_else(|| not_found(&format!("unknown task {id}")))
    }

    async fn session(&self, sid: &str) -> plasma_protocol::Result<crate::Session> {
        let sid = sid.to_owned();
        self.blocking(move |r| need(r, &sid)).await
    }

    async fn queued(&self, sid: &str, rid: &str) -> plasma_protocol::Result<(String, i64)> {
        let (sid, rid) = (sid.to_owned(), rid.to_owned());
        self.blocking(move |r| {
            r.aggregate_of(&sid, &[crate::kind::PROMPT_QUEUED])?
                .into_iter()
                .find(|e| has_request(e, &rid))
                .map(|e| {
                    let text = e.data.get("text").and_then(Value::as_str).unwrap_or("");
                    (text.to_owned(), e.created)
                })
                .ok_or_else(|| not_found(&format!("prompt {rid} is not in {sid}")).into())
        })
        .await
    }
}

fn task_row(r: &Reader, t: &crate::Task) -> Result<Value, LocalErr> {
    if t.session_id.is_empty() {
        return Ok(view::task(t, None));
    }
    let u = view::totals(&r.aggregate_of(&t.session_id, &view::USAGE_KINDS)?);
    Ok(view::task(t, Some(&u)))
}

fn need(r: &Reader, sid: &str) -> Result<crate::Session, LocalErr> {
    r.session(sid)?
        .val
        .ok_or_else(|| not_found(&format!("unknown session {sid}")).into())
}

fn has_request(e: &plasma_store::Event, rid: &str) -> bool {
    e.data.get("request_id").and_then(Value::as_str) == Some(rid)
}

fn is_archived(s: &plasma_store::Session) -> bool {
    s.metadata
        .as_ref()
        .and_then(|m| m.get("archived"))
        .and_then(Value::as_bool)
        == Some(true)
}

async fn attachments(files: &[PromptFile]) -> plasma_protocol::Result<Vec<Attachment>> {
    use tokio::io::AsyncReadExt;
    let mut out = Vec::new();
    for f in files {
        let path = url::Url::parse(&f.uri)
            .ok()
            .filter(|u| u.scheme() == "file")
            .and_then(|u| u.to_file_path().ok())
            .ok_or_else(|| bad_request(&format!("unsupported attachment {}", f.uri)))?;
        let file = tokio::fs::File::open(&path)
            .await
            .map_err(|e| bad_request(&format!("cannot read {}: {e}", path.display())))?;
        let len = file.metadata().await.map_or(0, |m| m.len());
        let mut buf = Vec::new();
        file.take(ATTACHMENT_CAP)
            .read_to_end(&mut buf)
            .await
            .map_err(|e| bad_request(&format!("cannot read {}: {e}", path.display())))?;
        let mut text = if buf.contains(&0) {
            "(binary file not shown)".to_owned()
        } else {
            String::from_utf8_lossy(&buf).into_owned()
        };
        if len > ATTACHMENT_CAP {
            text.push_str(&format!("\n(truncated at {ATTACHMENT_CAP} of {len} bytes)"));
        }
        out.push(Attachment {
            path: path.to_string_lossy().into_owned(),
            text,
        });
    }
    Ok(out)
}

async fn models(app: &App) -> Vec<Value> {
    let providers = app.k.providers();
    let want: Vec<&Provider> = providers
        .iter()
        .filter(|c| app.k.sandbox_directory().is_none() && c.models.is_empty())
        .collect();
    let http = app.k.http();
    let dir = app.k.discovery_dir();
    let found = futures_util::future::join_all(want.into_iter().map(|c| async {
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
            let models = listed.remove(&c.name).unwrap_or_else(|| {
                c.model_ids()
                    .into_iter()
                    .map(|id| Listed {
                        id,
                        ..Listed::default()
                    })
                    .collect()
            });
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
                "enabled": true,
                "variants": variants,
                "limit": {
                    "context": spec.context.or(m.context).unwrap_or(0),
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
    let diff = match git(
        dir,
        &["-c", "core.quotepath=false", "diff", "--numstat", "HEAD"],
    )
    .await
    {
        Some(out) => out,
        None => git(
            dir,
            &[
                "-c",
                "core.quotepath=false",
                "diff",
                "--numstat",
                "--cached",
            ],
        )
        .await
        .unwrap_or_default(),
    };
    let mut files: Vec<Value> = diff
        .lines()
        .filter_map(|l| {
            let mut it = l.splitn(3, '\t');
            let add = it.next()?.parse::<u64>().unwrap_or(0);
            let del = it.next()?.parse::<u64>().unwrap_or(0);
            Some(json!({ "file": it.next()?, "additions": add, "deletions": del, "status": "modified" }))
        })
        .collect();
    for l in git(
        dir,
        &["-c", "core.quotepath=false", "status", "--porcelain=v1"],
    )
    .await
    .unwrap_or_default()
    .lines()
    {
        let (Some(code), Some(raw_file)) = (l.get(..2), l.get(3..)) else {
            continue;
        };
        let bytes = code.as_bytes();
        let (x, y) = (bytes[0], bytes[1]);
        let state = match (x, y) {
            (b'?', b'?') | (b'A', b' ' | b'M' | b'T') => "added",
            (b'D', _) | (_, b'D') => "deleted",
            (b'R' | b'C' | b'M' | b'T', _) | (_, b'M' | b'T') => "modified",
            _ => continue,
        };
        let file = if matches!(x, b'R' | b'C') {
            raw_file
                .rsplit_once(" -> ")
                .map_or(raw_file, |(_, dst)| dst)
        } else {
            raw_file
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
    use std::sync::atomic::AtomicBool;
    struct StopOnDrop(Arc<AtomicBool>);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    log::debug!("fs.find walk root {}", root.display());
    let wait = Duration::from_secs(5);
    let found = Arc::new(Mutex::new((Vec::<(String, bool)>::new(), String::new())));
    let stop = Arc::new(AtomicBool::new(false));
    let _stop_on_drop = StopOnDrop(Arc::clone(&stop));
    let (tx, rx) = tokio::sync::oneshot::channel();
    let (walk_found, walk_root, walk_stop) = (Arc::clone(&found), root.clone(), Arc::clone(&stop));
    let spawned = std::thread::Builder::new()
        .name("walk".into())
        .spawn(move || {
            let q: Vec<char> = query
                .replace('\\', "/")
                .to_lowercase()
                .chars()
                .filter(|c| !c.is_whitespace())
                .collect();
            let allows = plasma_tools::walk_allows(&walk_root, home.as_deref());
            let mut seen = 0usize;
            for e in ignore::WalkBuilder::new(&walk_root)
                .filter_entry(move |e| allows(e.path()))
                .build()
                .flatten()
                .take(50_000)
            {
                if walk_stop.load(Ordering::Relaxed) {
                    break;
                }
                let Some(raw_rel) = e
                    .path()
                    .strip_prefix(&walk_root)
                    .ok()
                    .and_then(Path::to_str)
                else {
                    continue;
                };
                if raw_rel.is_empty() {
                    continue;
                }
                let rel = if std::path::MAIN_SEPARATOR == '\\' {
                    raw_rel.replace('\\', "/")
                } else {
                    raw_rel.to_owned()
                };
                seen += 1;
                let lower = rel.to_lowercase();
                let mut it = lower.chars();
                let matched = q.iter().all(|c| it.any(|x| x == *c));
                if matched || seen.is_multiple_of(256) {
                    let mut f = walk_found.lock().unwrap_or_else(PoisonError::into_inner);
                    f.1.clear();
                    f.1.push_str(&rel);
                    if matched {
                        f.0.push((rel, e.file_type().is_some_and(|t| t.is_dir())));
                    }
                }
            }
            let _ = tx.send(());
        });
    if spawned.is_ok() && tokio::time::timeout(wait, rx).await.is_err() {
        stop.store(true, Ordering::Relaxed);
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

fn id(prefix: &str) -> String {
    crate::id(prefix)
}

#[cfg(test)]
mod tests {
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
