//! The stdin handshake and the I/O edge that executes core effects.
//!
//! The CLI owns discovery and supervision: it writes one JSON handshake, closes
//! stdin, and the client talks only to the given endpoint. The SSE client
//! re-reads the registration file before every reconnect so a restarted server
//! is picked up without a restart of the UI.

use plasma_protocol::client::{
    ACLP_LIST, COMMAND_LIST, Client, CommandRequest, INTEGRATION_LIST, MCP_IMPORT_LIST, MCP_LIST,
    MERMAID_RENDER, MessageListQuery, Order, PromptFile, PromptRequest, SKILL_LIST, STEM_LIST,
    SessionCreateRequest, SessionListQuery, SessionUpdate, WorkflowRecentQuery,
    WorkflowSaveRequest, WorkflowStartRequest,
};
use plasma_protocol::sse::{EventClient, EventSource};
use plasma_protocol::{AttemptStatus, Endpoint, LocationQuery, USERNAME, supported};
use plasma_tui_core::{CatalogPart, Effect, Msg};
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead};
use std::sync::Arc;

/// The handshake version the CLI and the client must agree on.
pub const HANDSHAKE_VERSION: u32 = 1;

/// The version this binary reports and the CLI expects.
pub const CLIENT_VERSION: &str = env!("PLASMA_VERSION");

/// The tag that keeps this process's prompt ids apart from another client's:
/// the outbox counter restarts at 1 in every process.
pub fn process_tag() -> String {
    static PROCESS: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PROCESS
        .get_or_init(|| {
            let started = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |elapsed| elapsed.as_micros());
            format!("{started:x}{:x}", std::process::id())
        })
        .clone()
}

/// The server id this process sends for one outbox entry.
pub fn prompt_id(client_id: &str) -> String {
    plasma_tui_core::prompt::prompt_id(&process_tag(), client_id)
}

/// The one line `plasma-tui --version` prints, and the CLI probes for.
pub fn version_line() -> String {
    format!("plasma-tui {CLIENT_VERSION}")
}

/// The one-line JSON handshake on stdin.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Handshake {
    pub version: u32,
    pub endpoint: HandshakeEndpoint,
    /// The version the CLI resolved and probed before spawning this binary.
    #[serde(default)]
    pub client_version: Option<String>,
    #[serde(default)]
    pub registration_file: Option<String>,
    /// The client binary the CLI launched; a re-exec after a server upgrade
    /// runs it again, since the file may have been replaced.
    #[serde(default)]
    pub tui_bin: Option<String>,
    #[serde(default)]
    pub args: HandshakeArgs,
    /// The state the previous client left before an installed replacement
    /// relaunched the CLI. It names the session to reopen.
    #[serde(default)]
    pub initial_state: Option<ReloadState>,
}

/// The environment variable naming the file the CLI reads the reload state
/// from after it stops this client for an installed replacement.
pub const RELOAD_STATE_ENV: &str = "PLASMA_TUI_RELOAD_STATE";

/// The reload state the CLI hands from one client process to the next.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadState {
    pub intent: ReloadIntent,
    pub startup: ReloadStartup,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum ReloadIntent {
    Home {
        location: ReloadLocation,
    },
    Session {
        #[serde(rename = "sessionID")]
        session_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReloadLocation {
    pub directory: String,
    #[serde(
        rename = "workspaceID",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReloadStartup {
    pub route_consumed: bool,
    pub prompt_consumed: bool,
    #[serde(rename = "promptID", default, skip_serializing_if = "Option::is_none")]
    pub prompt_id: Option<String>,
}

impl ReloadState {
    /// The state that reopens `session_id`: the launch route and prompt are
    /// spent, so the next process never resumes or resubmits them.
    pub fn session(session_id: &str) -> Self {
        Self::spent(ReloadIntent::Session {
            session_id: session_id.to_string(),
        })
    }

    /// The state that reopens the empty prompt in `directory`.
    pub fn home(directory: &str) -> Self {
        Self::spent(ReloadIntent::Home {
            location: ReloadLocation {
                directory: directory.to_string(),
                workspace_id: None,
            },
        })
    }

    fn spent(intent: ReloadIntent) -> Self {
        Self {
            intent,
            startup: ReloadStartup {
                route_consumed: true,
                prompt_consumed: true,
                prompt_id: None,
            },
        }
    }
}

/// Record what the screen shows where the CLI reads it after stopping this
/// client. The CLI may kill the client at any moment, so the file is kept
/// current on every switch instead of written at exit. `None` removes the
/// file: the relaunch then follows the launch arguments.
pub fn write_reload_state(path: &std::path::Path, state: Option<&ReloadState>) -> io::Result<()> {
    let Some(state) = state else {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        };
    };
    let text = serde_json::to_string(state).map_err(io::Error::other)?;
    let partial = path.with_extension("partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandshakeEndpoint {
    pub url: String,
    #[serde(default)]
    pub auth: Option<HandshakeAuth>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct HandshakeAuth {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandshakeArgs {
    #[serde(rename = "sessionID")]
    pub session_id: Option<String>,
    #[serde(rename = "continue", default)]
    pub continue_session: bool,
    /// `--inline` asks for the inline viewport over `terminal.screen`.
    #[serde(default)]
    pub screen: Option<String>,
    /// The directory `plasma` was started in. The server may belong to a
    /// `plasma` started elsewhere, so its default location is not this one.
    #[serde(default)]
    pub directory: Option<String>,
}

/// The launch directory, for requests made before the first location read
/// resolves one.
static LAUNCH: std::sync::OnceLock<LocationQuery> = std::sync::OnceLock::new();

impl Handshake {
    /// Validate the versions and build the transport endpoint.
    pub fn endpoint(&self) -> Result<Endpoint, String> {
        if self.version != HANDSHAKE_VERSION {
            return Err(format!(
                "plasma-tui speaks handshake {HANDSHAKE_VERSION}, but the CLI sent {}. Rebuild both from the same revision.",
                self.version
            ));
        }
        if let Some(expected) = &self.client_version
            && expected != CLIENT_VERSION
        {
            return Err(format!(
                "plasma-tui version mismatch: the CLI expects {expected}, this binary is {CLIENT_VERSION}. Rebuild both from the same revision."
            ));
        }
        let mut endpoint = Endpoint::parse(&self.endpoint.url)
            .map_err(|error| format!("connection endpoint rejected: {error}"))?;
        if let Some(auth) = &self.endpoint.auth {
            if auth.username != USERNAME {
                return Err(format!(
                    "the server expected the Basic username {USERNAME}, but the handshake carried {}",
                    auth.username
                ));
            }
            endpoint = endpoint.with_password(auth.password.clone());
        }
        Ok(endpoint)
    }
}

/// The connected protocol pieces.
pub struct Session {
    pub client: Arc<Client>,
    pub events: EventClient,
}

static RAW_HANDSHAKE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The environment variable naming the server version a re-exec already
/// tried, so an upgrade re-execs at most once per server version.
pub const UPGRADED_ENV: &str = "PLASMA_TUI_UPGRADED";

#[cfg(unix)]
/// Replace this process with the installed client for a server running
/// `server_version`, handing it the same handshake on a fresh stdin plus the
/// state that reopens `state`. Returns only when the exec failed.
pub fn reexec(
    handshake: &Handshake,
    server_version: &str,
    state: Option<&ReloadState>,
) -> Result<std::convert::Infallible, String> {
    use std::os::unix::process::CommandExt;
    let raw = RAW_HANDSHAKE.get().ok_or("no handshake to hand over")?;
    let mut hs: serde_json::Value =
        serde_json::from_str(raw).map_err(|err| format!("invalid handshake: {err}"))?;
    if let Some(obj) = hs.as_object_mut() {
        obj.remove("clientVersion");
        if let Some(state) = state {
            obj.insert(
                "initialState".into(),
                serde_json::to_value(state).map_err(|err| err.to_string())?,
            );
        }
    }
    let bin = match &handshake.tui_bin {
        Some(bin) => std::path::PathBuf::from(bin),
        None => std::env::var_os("PLASMA_TUI_BIN")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .map_or_else(
                || std::env::current_exe().map_err(|err| err.to_string()),
                Ok,
            )?,
    };
    if !bin.is_file() {
        return Err(format!("{} is not a file", bin.display()));
    }
    let (rd, mut wr) = io::pipe().map_err(|err| err.to_string())?;
    io::Write::write_all(&mut wr, format!("{hs}\n").as_bytes()).map_err(|err| err.to_string())?;
    drop(wr);
    let err = std::process::Command::new(&bin)
        .stdin(rd)
        .env(UPGRADED_ENV, server_version)
        .exec();
    Err(format!("cannot start {}: {err}", bin.display()))
}

/// Read and decode the handshake from stdin.
pub fn read_handshake() -> Result<Handshake, String> {
    let mut line = String::new();
    io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|error| format!("could not read the handshake: {error}"))?;
    if line.trim().is_empty() {
        return Err(
            "plasma-tui is launched by `plasma`; it expects a JSON handshake on stdin".to_string(),
        );
    }
    let _ = RAW_HANDSHAKE.set(line.trim().to_string());
    serde_json::from_str(line.trim()).map_err(|error| format!("invalid handshake: {error}"))
}

/// Build the HTTP and SSE clients from a handshake.
pub fn connect(handshake: &Handshake) -> Result<Session, String> {
    let endpoint = handshake.endpoint()?;
    if let Some(dir) = &handshake.args.directory {
        let _ = LAUNCH.set(LocationQuery::directory(dir.clone()));
    }
    let client = Client::new(endpoint.clone())
        .map_err(|error| format!("could not build the HTTP client: {error}"))?;
    // HTTP follows the same registration file as the event stream, so both
    // reach a background server that restarted on a new address.
    let client = match &handshake.registration_file {
        Some(path) => client.with_registration(path, false),
        None => client,
    };
    let events = match &handshake.registration_file {
        Some(path) => EventClient::from_registration(path, false),
        None => EventClient::new(EventSource::Endpoint(endpoint)),
    }
    .map_err(|error| format!("could not build the event client: {error}"))?;
    Ok(Session {
        client: Arc::new(client),
        events,
    })
}

/// Pick the session to show before the stream connects. A relaunch after an
/// installed replacement reopens the session the previous client showed.
pub async fn initial_session(
    client: &Client,
    args: &HandshakeArgs,
    initial: Option<&ReloadState>,
) -> Result<Option<String>, String> {
    if let Some(ReloadState {
        intent: ReloadIntent::Session { session_id },
        ..
    }) = initial
    {
        return Ok(Some(session_id.clone()));
    }
    if let Some(session_id) = &args.session_id {
        return Ok(Some(session_id.clone()));
    }
    // Without `--continue` a launch opens on a fresh prompt; the first prompt
    // creates the session.
    if !args.continue_session {
        return Ok(None);
    }
    let page = client
        .sessions(&SessionListQuery {
            limit: Some(1),
            order: Some(Order::Desc),
            ..SessionListQuery::default()
        })
        .await
        .map_err(|error| error.to_string())?;
    Ok(page
        .data
        .into_iter()
        .find(|session| session.parent_id.is_none())
        .map(|session| session.id))
}

/// Execute one effect and return the reducer message it produced. Transport
/// failures are messages too: the reducer decides where the reason is shown.
pub async fn execute(client: &Client, location: Option<&LocationQuery>, effect: Effect) -> Msg {
    let location = location.or(LAUNCH.get());
    match effect {
        Effect::CreateSession { text, agent, model } => {
            let request = SessionCreateRequest {
                location: location.and_then(LocationQuery::get).map(|directory| {
                    plasma_protocol::LocationRef {
                        directory: directory.to_string(),
                    }
                }),
                agent,
                model,
            };
            match client.create_session(&request).await {
                Ok(info) => Msg::SessionCreated {
                    info: Box::new(info),
                    text,
                },
                Err(error) => Msg::SessionCreateFailed {
                    text,
                    message: error.to_string(),
                },
            }
        }
        Effect::FetchSessions { limit } => match client
            .sessions(&SessionListQuery {
                limit: Some(limit),
                order: Some(Order::Desc),
                tree: true,
                ..SessionListQuery::default()
            })
            .await
        {
            Ok(page) => Msg::SessionsLoaded(page.data),
            Err(error) => Msg::CatalogFailed {
                part: CatalogPart::Sessions,
                error: error.to_string(),
            },
        },
        Effect::FetchModels => match client.models(location).await {
            Ok(models) => Msg::ModelsLoaded(models),
            Err(error) => Msg::CatalogFailed {
                part: CatalogPart::Models,
                error: error.to_string(),
            },
        },
        Effect::FetchAgents => match client.agents(location).await {
            Ok(agents) => Msg::AgentsLoaded(agents),
            Err(error) => Msg::CatalogFailed {
                part: CatalogPart::Agents,
                error: error.to_string(),
            },
        },
        // A catalogue the server does not serve loads empty, without a read.
        Effect::FetchCommands if !supported(COMMAND_LIST.id) => Msg::CommandsLoaded(Vec::new()),
        Effect::FetchCommands => match client.commands(location).await {
            Ok(commands) => Msg::CommandsLoaded(commands),
            Err(error) => Msg::CatalogFailed {
                part: CatalogPart::Commands,
                error: error.to_string(),
            },
        },
        Effect::FetchReferences => match client.references(location).await {
            Ok(references) => Msg::ReferencesLoaded(references),
            Err(error) => Msg::CatalogFailed {
                part: CatalogPart::References,
                error: error.to_string(),
            },
        },
        Effect::FetchSession { session_id } => client
            .session(&session_id)
            .await
            .map_or_else(reread_failed, |info| Msg::SessionLoaded(Box::new(info))),
        // A best-effort state read: an older server without the route keeps
        // the event-driven state and is not reported as a failed action.
        // A failed lookup leaves the popup on agents and references; it is
        // retried on the next keystroke, so it is not reported.
        Effect::FindFiles { query } => client
            .find_files(
                &plasma_tui_core::fuzzy::candidates_query(&query),
                FIND_LIMIT,
                location,
            )
            .await
            .map_or(Msg::ActionCompleted, |list| Msg::FilesFound {
                query,
                directory: list.location.directory,
                entries: list.data,
            }),
        Effect::FetchActive { generation } => client.active_sessions().await.map_or_else(
            |error| {
                if error.is_retryable() {
                    return Msg::ReadRetry;
                }
                Msg::ActionCompleted
            },
            |sessions| Msg::ActiveLoaded {
                sessions,
                generation,
            },
        ),
        Effect::FetchMessages {
            session_id,
            limit,
            cursor,
            generation,
        } => {
            let older = cursor.is_some();
            let page = client
                .messages(
                    &session_id,
                    &MessageListQuery {
                        limit: Some(limit),
                        order: if older { None } else { Some(Order::Desc) },
                        cursor,
                    },
                )
                .await;
            let page = match page {
                Ok(page) => page,
                Err(error) if older => {
                    return Msg::OlderMessagesFailed {
                        session_id,
                        message: error.to_string(),
                    };
                }
                Err(error) => return reread_failed(error),
            };
            let mut messages = page.data;
            messages.reverse();
            let cursor = page.cursor.next;
            if older {
                Msg::OlderMessagesLoaded {
                    session_id,
                    messages,
                    cursor,
                }
            } else {
                Msg::MessagesLoaded {
                    session_id,
                    messages,
                    cursor,
                    generation,
                }
            }
        }
        Effect::FetchPermissions {
            session_id,
            generation,
        } => match client.permissions(&session_id).await {
            Ok(requests) => Msg::PermissionsLoaded {
                session_id,
                requests,
                generation,
            },
            Err(error) => Msg::QueueReadFailed {
                session_id,
                generation,
                forms: false,
                retryable: error.is_retryable(),
            },
        },
        Effect::FetchForms {
            session_id,
            generation,
        } => match client.forms(&session_id).await {
            Ok(forms) => Msg::FormsLoaded {
                session_id,
                forms,
                generation,
            },
            Err(error) => Msg::QueueReadFailed {
                session_id,
                generation,
                forms: true,
                retryable: error.is_retryable(),
            },
        },
        Effect::FetchTasks { session_id } => {
            client
                .tasks(&session_id)
                .await
                .map_or_else(reread_failed, |tasks| Msg::TasksLoaded {
                    session_id,
                    tasks,
                })
        }
        Effect::FetchWorkflows { session_id } => client.workflows(&session_id).await.map_or_else(
            |error| Msg::CatalogFailed {
                part: CatalogPart::Workflows,
                error: error.to_string(),
            },
            |runs| Msg::WorkflowsLoaded { session_id, runs },
        ),
        Effect::FetchWorkflowRecent => client
            .recent_workflows(&WorkflowRecentQuery {
                session_id: None,
                limit: Some(20),
            })
            .await
            .map_or_else(
                |error| Msg::CatalogFailed {
                    part: CatalogPart::Workflows,
                    error: error.to_string(),
                },
                Msg::WorkflowRecentLoaded,
            ),
        Effect::FetchWorkflowDefinitions { session_id } => {
            client.workflow_definitions(&session_id).await.map_or_else(
                |error| Msg::CatalogFailed {
                    part: CatalogPart::Workflows,
                    error: error.to_string(),
                },
                |definitions| Msg::WorkflowDefinitionsLoaded {
                    session_id,
                    definitions,
                },
            )
        }
        Effect::ReadWorkflowScript {
            session_id,
            workflow,
            input,
        } => match client.workflow_script(&session_id, &workflow).await {
            Ok(source) => Msg::WorkflowScriptLoaded {
                session_id,
                workflow,
                input,
                script: source.script,
            },
            Err(error) => Msg::WorkflowScriptFailed {
                session_id,
                workflow,
                input,
                message: error.to_string(),
            },
        },
        Effect::StartWorkflow {
            session_id,
            workflow,
            input,
            digest,
        } => client
            .start_workflow(
                &session_id,
                &WorkflowStartRequest {
                    workflow,
                    input,
                    args: None,
                    script: None,
                    path: None,
                    digest,
                },
            )
            .await
            .map_or_else(
                |error| Msg::WorkflowActionFailed {
                    message: error.to_string(),
                },
                |run| Msg::WorkflowStarted(Box::new(run)),
            ),
        Effect::PauseWorkflow { run_id } => client.pause_workflow(&run_id).await.map_or_else(
            |error| Msg::WorkflowActionFailed {
                message: error.to_string(),
            },
            |_| Msg::ActionCompleted,
        ),
        Effect::ResumeWorkflow { run_id } => client.resume_workflow(&run_id).await.map_or_else(
            |error| Msg::WorkflowActionFailed {
                message: error.to_string(),
            },
            |_| Msg::ActionCompleted,
        ),
        Effect::CancelWorkflow { run_id } => client.cancel_workflow(&run_id).await.map_or_else(
            |error| Msg::WorkflowActionFailed {
                message: error.to_string(),
            },
            |_| Msg::ActionCompleted,
        ),
        Effect::SkipWorkflowStep { run_id, step_id } => client
            .skip_workflow_step(&run_id, &step_id)
            .await
            .map_or_else(
                |error| Msg::WorkflowActionFailed {
                    message: error.to_string(),
                },
                |_| Msg::ActionCompleted,
            ),
        Effect::RestartTask { task_id } => client.restart_task(&task_id).await.map_or_else(
            |error| Msg::WorkflowActionFailed {
                message: error.to_string(),
            },
            |_| Msg::ActionCompleted,
        ),
        Effect::CancelTasks { task_ids } => {
            let mut first = None;
            for task_id in task_ids {
                if let Err(error) = client.cancel_task(&task_id).await {
                    first.get_or_insert(error.to_string());
                }
            }
            first.map_or(Msg::ActionCompleted, failed)
        }
        Effect::SaveWorkflow {
            run_id,
            name,
            scope,
        } => client
            .save_workflow(
                &run_id,
                &WorkflowSaveRequest {
                    name,
                    scope: scope.wire(),
                    overwrite: false,
                },
            )
            .await
            .map_or_else(
                |error| Msg::WorkflowActionFailed {
                    message: error.to_string(),
                },
                |definition| Msg::WorkflowSaved(Box::new(definition)),
            ),
        Effect::PersistApprovals(approvals) => crate::state::save(&approvals).map_or_else(
            |message| Msg::WorkflowActionFailed { message },
            |()| Msg::ActionCompleted,
        ),
        Effect::FetchWorkflow { run_id } => client
            .workflow(&run_id)
            .await
            .map_or_else(read_failed, |detail| Msg::WorkflowLoaded(Box::new(detail))),
        Effect::FetchLocation => client
            .location(location)
            .await
            .map_or_else(read_failed, |info| Msg::LocationLoaded(Box::new(info))),
        Effect::FetchConfig => client
            .config(location)
            .await
            .map_or_else(read_failed, Msg::ConfigLoaded),
        Effect::RenderMermaid { source, width, .. } if !supported(MERMAID_RENDER.id) => {
            Msg::MermaidRendered {
                diagram: None,
                source,
                width,
            }
        }
        Effect::RenderMermaid {
            source,
            width,
            ascii,
        } => Msg::MermaidRendered {
            diagram: client
                .render_mermaid_with_glyphs(&source, width, ascii)
                .await
                .ok()
                .flatten(),
            source,
            width,
        },
        // A location without a repository has no branch; that is not a failure
        // worth a notice.
        Effect::FetchVcs => Msg::VcsLoaded {
            branch: client
                .vcs(location)
                .await
                .ok()
                .and_then(|info| info.branch.current),
        },
        Effect::FetchInput {
            token,
            session_id,
            input_id,
        } => match client.input(&session_id, &input_id).await {
            Ok(Some(receipt))
                if receipt.session_id == session_id && receipt.request_id == input_id =>
            {
                Msg::InputReceiptFetched { token, receipt }
            }
            Ok(None) => Msg::InputReceiptAbsent {
                token,
                session_id,
                input_id,
            },
            Ok(Some(_)) => Msg::InputReceiptFailed {
                token,
                session_id,
                input_id,
                error: plasma_protocol::Error::Malformed(
                    "input receipt identity mismatch".to_string(),
                ),
            },
            Err(error) => Msg::InputReceiptFailed {
                token,
                session_id,
                input_id,
                error,
            },
        },
        Effect::AdmitPrompt {
            intent,
            client_id,
            prompt_id,
            session_id,
            text,
            files,
        } => {
            let request = PromptRequest {
                files: files
                    .iter()
                    .filter_map(|file| {
                        PromptFile::local(&file.absolute, &file.path, file.start, file.end)
                    })
                    .collect(),
                text,
                id: Some(prompt_id),
                delivery: Some(intent),
            };
            match client.prompt(&session_id, &request).await {
                Ok(item)
                    if item.session_id == session_id
                        && request.id.as_deref() == Some(item.id.as_str()) =>
                {
                    Msg::PromptAdmitted {
                        client_id,
                        item: Box::new(item),
                    }
                }
                Ok(_) => Msg::PromptChecking { client_id },
                Err(
                    plasma_protocol::Error::Retryable(_)
                    | plasma_protocol::Error::Malformed(_)
                    | plasma_protocol::Error::Conflict(_),
                ) => Msg::PromptChecking { client_id },
                Err(error) => Msg::PromptRejected {
                    client_id,
                    reason: error.to_string(),
                },
            }
        }
        Effect::RunCommand {
            session_id,
            name,
            text,
        } => client
            .command(&session_id, &CommandRequest { name, text })
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::ActionCompleted),
        Effect::RunShell {
            session_id,
            command,
            background,
        } => client
            .user_shell(&session_id, &command, background)
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::ActionCompleted),
        Effect::Interrupt { session_id } => client
            .interrupt(&session_id)
            .await
            .map_or_else(|error| failed(error.to_string()), |_| Msg::ActionCompleted),
        Effect::Background { session_id } => client
            .background(&session_id)
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::ActionCompleted),
        Effect::FetchModelSelection => client
            .model_selection()
            .await
            .map_or(Msg::ActionCompleted, Msg::ModelSelectionLoaded),
        Effect::SelectModel(update) => Msg::ModelSelectionSaved {
            result: client
                .select_model(&update)
                .await
                .map_err(|e| e.to_string()),
            session_id: update.session_id,
        },
        Effect::ReplyPermission {
            session_id,
            request_id,
            decision,
        } => match client
            .reply_permission(&session_id, &request_id, decision, None)
            .await
        {
            Ok(()) => Msg::ActionCompleted,
            Err(error) => failed_in(session_id, error.to_string()),
        },
        Effect::ReplyForm {
            session_id,
            form_id,
            answer,
        } => match client.reply_question(&form_id, answer).await {
            Ok(()) => Msg::ActionCompleted,
            Err(error) => failed_in(session_id, error.to_string()),
        },
        Effect::CancelForm {
            session_id,
            form_id,
        } => match client.cancel_question(&form_id).await {
            Ok(()) => Msg::ActionCompleted,
            Err(error) => failed_in(session_id, error.to_string()),
        },
        Effect::FetchQuestions => match client.questions().await {
            Ok(questions) => Msg::QuestionsLoaded(questions),
            Err(_) => Msg::ActionCompleted,
        },
        // The runtime performs these before effects reach this edge.
        Effect::SetScreen { .. }
        | Effect::Quit
        | Effect::ClearScreen
        | Effect::PersistSettings(_)
        | Effect::CopyText { .. }
        | Effect::CopyTranscript
        | Effect::RecoverDraft => Msg::ActionCompleted,
        Effect::UpdateSession {
            session_id,
            title,
            metadata,
        } => client
            .update_session(&session_id, &SessionUpdate { title, metadata })
            .await
            .map_or_else(
                |error| failed(error.to_string()),
                |()| Msg::SessionPatched { session_id },
            ),
        Effect::ForkSession { session_id } => client.fork_session(&session_id).await.map_or_else(
            |error| failed(error.to_string()),
            |info| Msg::SessionForked(Box::new(info)),
        ),
        Effect::Compact { session_id } => client
            .compact(&session_id)
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::ActionCompleted),
        Effect::Generate {
            session_id,
            question,
        } => Msg::BtwAnswered {
            answer: client
                .generate(&session_id, &question)
                .await
                .map(|answer| answer.text)
                .map_err(|error| error.to_string()),
            question,
        },
        Effect::RetryNow { session_id } => Msg::RetryFinished {
            result: client
                .retry(&session_id)
                .await
                .map(|response| response.retried)
                .map_err(|error| error.to_string()),
            session_id,
        },
        Effect::Undo {
            session_id,
            message_id,
            text,
            queued,
            running,
        } => match undo(client, &session_id, &message_id, queued, running).await {
            Ok(()) => Msg::Undone {
                session_id,
                message_id,
                text,
            },
            Err(error) => failed(error.to_string()),
        },
        Effect::Redo { session_id } => client.revert_clear(&session_id).await.map_or_else(
            |error| failed(error.to_string()),
            |()| Msg::Redone { session_id },
        ),
        Effect::ExportSession { session_id, format } => {
            match client.export_session(&session_id).await {
                Ok(export) => match crate::export::write(&session_id, &export, format) {
                    Ok(path) => Msg::Notice {
                        text: format!("exported to {}", path.display()),
                        error: false,
                    },
                    Err(error) => failed(error),
                },
                Err(error) => failed(error.to_string()),
            }
        }
        Effect::FetchSkills if !supported(SKILL_LIST.id) => Msg::SkillsLoaded(Vec::new()),
        Effect::FetchSkills => client.skills(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Skills, error),
            Msg::SkillsLoaded,
        ),
        Effect::FetchMcp if !supported(MCP_LIST.id) => Msg::McpLoaded(Vec::new()),
        Effect::FetchMcp => client.mcp_servers(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Mcp, error),
            Msg::McpLoaded,
        ),
        Effect::FetchStems if !supported(STEM_LIST.id) => Msg::StemsLoaded(Vec::new()),
        Effect::FetchStems => client.stems(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Stems, error),
            Msg::StemsLoaded,
        ),
        Effect::RunStem { name } => client
            .stem_run(&name, location)
            .await
            .map_or_else(|error| failed(error.to_string()), |_| Msg::StemsChanged),
        Effect::SetStem {
            name,
            enabled,
            model,
        } => client
            .stem_set(
                &name,
                &plasma_protocol::StemPatch { enabled, model },
                location,
            )
            .await
            .map_or_else(|error| failed(error.to_string()), |_| Msg::StemsChanged),
        Effect::RemoveStem { name } => client
            .stem_remove(&name, location)
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::StemsChanged),
        Effect::FetchSkillSettings => {
            client
                .skill_settings()
                .await
                .map_or_else(read_failed, |settings| Msg::SkillSettingsLoaded {
                    settings,
                    saved: false,
                })
        }
        Effect::SetSkillSettings(patch) => client.set_skill_settings(&patch).await.map_or_else(
            |error| failed(error.to_string()),
            |settings| Msg::SkillSettingsLoaded {
                settings,
                saved: true,
            },
        ),
        Effect::SetCompactionAt(at) => client.set_compaction_at(at).await.map_or_else(
            |error| failed(error.to_string()),
            |s| Msg::CompactionAtSaved(s.at),
        ),
        Effect::FetchAclp if !supported(ACLP_LIST.id) => Msg::AclpLoaded(Vec::new()),
        Effect::FetchAclp => client.aclp(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Aclp, error),
            Msg::AclpLoaded,
        ),
        Effect::SetAclp { name, enabled } => client
            .aclp_set(&name, enabled, location)
            .await
            .map_or_else(|error| failed(error.to_string()), |_| Msg::AclpChanged),
        Effect::TestAclp { name } => {
            let result = client
                .aclp_test(&name, location)
                .await
                .map_err(|error| error.to_string());
            Msg::AclpTested { name, result }
        }
        Effect::FetchIntegrations if !supported(INTEGRATION_LIST.id) => {
            Msg::IntegrationsLoaded(Vec::new())
        }
        Effect::FetchIntegrations => client.integrations(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Integrations, error),
            Msg::IntegrationsLoaded,
        ),
        Effect::FetchMcpConfig { name } => client.mcp_config(&name, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            Msg::McpConfigLoaded,
        ),
        Effect::FetchMcpCandidates if !supported(MCP_IMPORT_LIST.id) => {
            Msg::McpCandidates(Vec::new())
        }
        Effect::FetchMcpCandidates => client
            .mcp_candidates(location)
            .await
            .map_or_else(|_| Msg::McpCandidates(Vec::new()), Msg::McpCandidates),
        Effect::SaveMcp { save } => {
            let secrets = |v: &[(String, Option<plasma_tui_core::manage::Secret>)]| {
                v.iter()
                    .map(|(k, s)| (k.clone(), s.as_ref().map(|s| s.0.clone())))
                    .collect()
            };
            let draft = plasma_protocol::McpDraft {
                layer: save.layer.clone(),
                replace: save.edit,
                url: save.url.clone(),
                command: save.command.clone(),
                args: save.args.clone(),
                env: secrets(&save.env),
                headers: secrets(&save.headers),
                ..plasma_protocol::McpDraft::default()
            };
            client
                .mcp_set(&save.name, &draft, location)
                .await
                .map_or_else(
                    |error| Msg::ManageFailed {
                        message: error.to_string(),
                    },
                    |_| Msg::McpSaved {
                        name: save.name.clone(),
                        edit: save.edit,
                    },
                )
        }
        Effect::RemoveMcp { name } => client.mcp_remove(&name, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            |()| Msg::McpChanged,
        ),
        Effect::LoginMcp { name } => client.mcp_login(&name, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            |login| Msg::Notice {
                text: format!(
                    "log in to {name} in your browser; if it did not open: {}",
                    login.url
                ),
                error: false,
            },
        ),
        Effect::LogoutMcp { name } => client.mcp_logout(&name, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            |()| Msg::McpChanged,
        ),
        Effect::ImportMcp { ids } => client.mcp_import(&ids, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            Msg::McpImported,
        ),
        Effect::AddAclp { save } => {
            let draft = plasma_protocol::AclpDraft {
                name: save.name.clone(),
                url: save.url.clone(),
                events: save.events.clone(),
                preset: save.preset.clone(),
                delivery: Some(save.delivery.clone()).filter(|d| !d.is_empty()),
                deadline_ms: None,
                token: save.token.clone(),
                global: save.global,
            };
            client.aclp_add(&draft, location).await.map_or_else(
                |error| Msg::ManageFailed {
                    message: error.to_string(),
                },
                |_| Msg::AclpAdded {
                    name: save.name.clone(),
                },
            )
        }
        Effect::RemoveAclp { name } => client.aclp_remove(&name, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            |()| Msg::AclpChanged,
        ),
        Effect::ToggleMcp { name, connect } => client
            .mcp_connect(location, &name, connect)
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::McpChanged),
        Effect::ConnectKey { integration, key } => client
            .connect_key(location, &integration, &key)
            .await
            .map_or_else(
                |error| failed(error.to_string()),
                |()| Msg::IntegrationConnected { integration },
            ),
        Effect::ConnectCustom {
            name,
            base_url,
            key,
        } => client
            .connect_custom(location, &name, &base_url, key.as_deref())
            .await
            .map_or_else(
                |error| failed(error.to_string()),
                |()| Msg::IntegrationConnected { integration: name },
            ),
        Effect::ConnectOAuth {
            integration,
            method,
        } => client
            .connect_oauth(location, &integration, &method)
            .await
            .map_or_else(
                |error| failed(error.to_string()),
                |attempt| {
                    let browser = std::env::var("BROWSER").ok();
                    let opener = browser.clone().unwrap_or_else(|| {
                        if cfg!(target_os = "macos") {
                            "open"
                        } else if cfg!(target_os = "android") {
                            "termux-open-url"
                        } else if cfg!(windows) {
                            "rundll32"
                        } else {
                            "xdg-open"
                        }
                        .to_owned()
                    });
                    let mut opener = tokio::process::Command::new(opener);
                    if browser.is_none() && cfg!(windows) {
                        opener.arg("url.dll,FileProtocolHandler");
                    }
                    let _ = opener
                        .arg(&attempt.url)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .spawn();
                    Msg::OAuthStarted {
                        integration,
                        attempt,
                    }
                },
            ),
        Effect::AwaitOAuth {
            integration,
            attempt,
        } => {
            let status =
                poll_attempt(|| client.oauth_status(location, &integration, &attempt)).await;
            attempt_outcome(integration, status)
        }
        Effect::CompleteOAuth {
            integration,
            attempt,
            code,
        } => match client
            .complete_oauth(location, &integration, &attempt, Some(&code))
            .await
        {
            Ok(()) => Msg::Notice {
                text: format!("{integration} accepted the code"),
                error: false,
            },
            Err(error) => failed(error.to_string()),
        },
        Effect::ConnectCommand {
            integration,
            method,
        } => match client
            .connect_command(location, &integration, &method)
            .await
        {
            Ok(started) => {
                let status = poll_attempt(|| {
                    client.command_status(location, &integration, &started.attempt_id)
                })
                .await;
                attempt_outcome(integration, status)
            }
            Err(error) => failed(error.to_string()),
        },
        Effect::FetchInspectContext { session_id } => Msg::InspectContextLoaded {
            result: client
                .context_breakdown(&session_id)
                .await
                .map_err(|error| error.to_string()),
            session_id,
        },
        Effect::FetchInspectTools { session_id } => Msg::InspectToolsLoaded {
            result: client
                .session_tools(&session_id)
                .await
                .map_err(|error| error.to_string()),
            session_id,
        },
        Effect::FetchContext { session_id } => {
            client.context_breakdown(&session_id).await.map_or_else(
                |error| failed(error.to_string()),
                |breakdown| Msg::Notice {
                    text: plasma_tui_core::report::context(&breakdown),
                    error: false,
                },
            )
        }
        Effect::FetchDiff { session_id } => client.session_diff(&session_id).await.map_or_else(
            |error| failed(error.to_string()),
            |files| Msg::Notice {
                text: plasma_tui_core::report::diff(&files),
                error: false,
            },
        ),
        Effect::FetchStatus => match client.server_info().await {
            Ok(info) => {
                let servers = if supported(MCP_LIST.id) {
                    client
                        .mcp_servers(location)
                        .await
                        .map_err(|error| error.to_string())
                } else {
                    Err("not available in this build".to_string())
                };
                Msg::Notice {
                    text: plasma_tui_core::report::status(
                        &info,
                        servers.as_deref().map_err(String::as_str),
                    ),
                    error: false,
                }
            }
            Err(error) => failed(error.to_string()),
        },
        Effect::MoveSession {
            session_id,
            directory,
        } => match expand_dir(&directory, |k| std::env::var(k).ok()) {
            Ok(directory) => client
                .move_session(&session_id, &directory)
                .await
                .map_or_else(
                    |error| failed(error.to_string()),
                    |()| Msg::SessionPatched { session_id },
                ),
            Err(error) => failed(error),
        },
        Effect::ChangeLocation { directory } => {
            match expand_dir(&directory, |k| std::env::var(k).ok()) {
                Ok(directory) => client
                    .location(Some(&LocationQuery::directory(directory)))
                    .await
                    .map_or_else(
                        |error| failed(error.to_string()),
                        |info| Msg::LocationLoaded(Box::new(info)),
                    ),
                Err(error) => failed(error),
            }
        }
    }
}

/// How often a connect attempt is polled, and for how long.
const ATTEMPT_POLL: std::time::Duration = std::time::Duration::from_secs(1);
const ATTEMPT_POLLS: u32 = 600;

/// Poll an OAuth or command attempt until it stops being pending.
async fn poll_attempt<F, R>(status: F) -> plasma_protocol::Result<AttemptStatus>
where
    F: Fn() -> R,
    R: std::future::Future<Output = plasma_protocol::Result<AttemptStatus>>,
{
    for _ in 0..ATTEMPT_POLLS {
        let current = status().await?;
        if current.status != "pending" {
            return Ok(current);
        }
        tokio::time::sleep(ATTEMPT_POLL).await;
    }
    Ok(AttemptStatus {
        status: "failed".to_string(),
        message: Some("the connect attempt timed out".to_string()),
    })
}

fn attempt_outcome(integration: String, status: plasma_protocol::Result<AttemptStatus>) -> Msg {
    match status {
        Ok(status) if status.status == "complete" => Msg::IntegrationConnected { integration },
        Ok(status) => Msg::Notice {
            text: format!(
                "could not connect {integration}: {}",
                status.message.as_deref().unwrap_or(&status.status)
            ),
            error: true,
        },
        Err(error) => failed(error.to_string()),
    }
}

/// Take back one prompt: a queued one is cancelled; a delivered one waits for
/// the session to go idle, interrupting a running turn, then stages a revert.
async fn undo(
    client: &Client,
    session_id: &str,
    message_id: &str,
    queued: bool,
    running: bool,
) -> plasma_protocol::Result<()> {
    if queued {
        return client.cancel_inbox(session_id, message_id).await;
    }
    if running {
        client.interrupt(session_id).await?;
        client.wait_idle(session_id).await?;
    }
    client.revert_stage(session_id, message_id).await
}

/// The `@` candidates one search returns. The server narrows the set to the
/// paths every token of the query matches; the client's scorer ranks them.
const FIND_LIMIT: u32 = 1_000;

/// Whether an effect changes server state and must run in emission order.
///
/// Reads run concurrently; their responses are reconciled by the reducer.
/// An interrupt is not ordered: it must never wait behind a slow admission,
/// and neither is a move to the background.
/// A shell command is not ordered either: the server answers only when the
/// command exits, and replies and prompts must not wait behind it.
/// Reads that answer with the latest state, so a repeat while one is in
/// flight only needs one more read after it.
pub fn coalesce_key(effect: &Effect) -> Option<String> {
    match effect {
        Effect::FetchModels => Some("models".to_owned()),
        Effect::FetchTasks { session_id } => Some(format!("tasks:{session_id}")),
        Effect::FetchWorkflows { session_id } => Some(format!("workflows:{session_id}")),
        Effect::FetchWorkflow { run_id } => Some(format!("workflow:{run_id}")),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn model_refreshes_share_one_in_flight_slot() {
    assert_eq!(
        coalesce_key(&Effect::FetchModels).as_deref(),
        Some("models")
    );
    assert!(!is_ordered(&Effect::FetchModels));
}

pub fn is_ordered(effect: &Effect) -> bool {
    !matches!(
        effect,
        Effect::FetchSessions { .. }
            | Effect::FetchSession { .. }
            | Effect::FetchMessages { .. }
            | Effect::FetchActive { .. }
            | Effect::FindFiles { .. }
            | Effect::FetchPermissions { .. }
            | Effect::FetchForms { .. }
            | Effect::FetchQuestions
            | Effect::FetchTasks { .. }
            | Effect::FetchWorkflows { .. }
            | Effect::FetchWorkflowRecent
            | Effect::FetchWorkflowDefinitions { .. }
            | Effect::ReadWorkflowScript { .. }
            | Effect::FetchWorkflow { .. }
            | Effect::FetchLocation
            | Effect::FetchModelSelection
            | Effect::FetchConfig
            | Effect::FetchVcs
            | Effect::RenderMermaid { .. }
            | Effect::FetchModels
            | Effect::FetchAgents
            | Effect::FetchCommands
            | Effect::FetchReferences
            | Effect::Interrupt { .. }
            | Effect::CancelTasks { .. }
            | Effect::Background { .. }
            | Effect::RunShell { .. }
            | Effect::SetScreen { .. }
            | Effect::Quit
            | Effect::ClearScreen
            | Effect::PersistSettings(_)
            | Effect::CopyText { .. }
            | Effect::CopyTranscript
            | Effect::RecoverDraft
            | Effect::Generate { .. }
            | Effect::ExportSession { .. }
            | Effect::FetchSkills
            | Effect::FetchSkillSettings
            | Effect::FetchMcp
            | Effect::FetchStems
            | Effect::FetchAclp
            | Effect::FetchMcpConfig { .. }
            | Effect::FetchMcpCandidates
            | Effect::SetAclp { .. }
            | Effect::TestAclp { .. }
            | Effect::FetchIntegrations
            | Effect::AwaitOAuth { .. }
            | Effect::ConnectCommand { .. }
            | Effect::FetchContext { .. }
            | Effect::FetchInspectContext { .. }
            | Effect::FetchInspectTools { .. }
            | Effect::FetchDiff { .. }
            | Effect::FetchStatus
    )
}

/// A typed directory with a leading `~` and every `$NAME` or `${NAME}`
/// replaced from `var`, the way a shell would; an unset name is an error.
pub fn expand_dir(dir: &str, var: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    let home = || var("HOME").ok_or_else(|| "HOME is not set".to_string());
    let (mut out, rest) = match dir.strip_prefix('~') {
        Some("") => return home(),
        Some(rest) if rest.starts_with('/') => (home()?, rest),
        _ => (String::new(), dir),
    };
    let mut chars = rest.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        let braced = chars.next_if_eq(&'{').is_some();
        let mut name = String::new();
        while let Some(&n) = chars.peek() {
            if braced && n == '}' {
                chars.next();
                break;
            }
            if !(braced || n.is_ascii_alphanumeric() || n == '_') {
                break;
            }
            name.push(n);
            chars.next();
        }
        if name.is_empty() {
            out.push('$');
            continue;
        }
        out.push_str(&var(&name).ok_or_else(|| format!("/cd: ${name} is not set"))?);
    }
    Ok(out)
}

fn failed(message: String) -> Msg {
    Msg::ActionFailed {
        session_id: None,
        message,
    }
}

fn failed_in(session_id: String, message: String) -> Msg {
    Msg::ActionFailed {
        session_id: Some(session_id),
        message,
    }
}

fn read_failed(error: plasma_protocol::Error) -> Msg {
    if error.is_retryable() {
        return Msg::ActionCompleted;
    }
    failed(error.to_string())
}

fn reread_failed(error: plasma_protocol::Error) -> Msg {
    if error.is_retryable() {
        return Msg::ReadRetry;
    }
    failed(error.to_string())
}

fn catalog_failed(part: CatalogPart, error: plasma_protocol::Error) -> Msg {
    Msg::CatalogFailed {
        part,
        error: error.to_string(),
    }
}

/// The command that resumes a session, cyan when `color` since it is meant to be copied.
pub fn resume_line(id: &str, color: bool) -> String {
    let line = format!("plasma -s {}", shell_word(id));
    if color {
        format!("\x1b[36m{line}\x1b[0m")
    } else {
        line
    }
}

/// A word that is safe to paste into a POSIX shell: plain when every
/// character is, single-quoted otherwise.
pub fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_.:/@%+=,-".contains(c));
    if plain {
        return word.to_string();
    }
    format!("'{}'", word.replace('\'', "'\\''"))
}
