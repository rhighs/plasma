//! Launch options and the I/O edge that executes core effects.

use plasma_protocol::client::{
    ACLP_LIST, COMMAND_LIST, Client, CommandRequest, INTEGRATION_LIST, MCP_IMPORT_LIST, MCP_LIST,
    MERMAID_RENDER, MessageListQuery, Order, PromptFile, PromptRequest, SKILL_LIST,
    SessionCreateRequest, SessionListQuery, SessionUpdate,
};
use plasma_protocol::{AttemptStatus, LocationQuery, supported};
use plasma_tui_core::{CatalogPart, Effect, Msg};

pub(crate) const VERSION: &str = env!("PLASMA_VERSION");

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

/// Options for starting the foreground TUI.
#[derive(Debug, Clone, Default)]
pub struct LaunchArgs {
    pub session_id: Option<String>,
    pub continue_session: bool,
    /// `--inline` asks for the inline viewport over `terminal.screen`.
    pub screen: Option<String>,
    /// The directory `plasma` was started in.
    pub directory: Option<String>,
}

/// Pick the session to open, if requested.
pub async fn initial_session(client: &Client, args: &LaunchArgs) -> Result<Option<String>, String> {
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
        Effect::CancelTasks { task_ids } => {
            let mut first = None;
            for task_id in task_ids {
                if let Err(error) = client.cancel_task(&task_id).await {
                    first.get_or_insert(error.to_string());
                }
            }
            first.map_or(Msg::ActionCompleted, failed)
        }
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
