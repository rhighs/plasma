use crate::sandbox::Sandbox;
use plasma_protocol::LocationQuery;
use plasma_protocol::client::{
    Client, CommandRequest, MessageListQuery, Order, PromptFile, PromptRequest,
    SessionCreateRequest, SessionListQuery, SessionUpdate,
};
use plasma_tui_core::{CatalogPart, Effect, Msg};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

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

pub fn prompt_id(client_id: &str) -> String {
    plasma_tui_core::prompt::prompt_id(&process_tag(), client_id)
}

#[derive(Debug, Clone, Default)]
pub struct LaunchArgs {
    pub sandbox: Option<String>,
    pub data_dir: Option<std::path::PathBuf>,
    pub session_id: Option<String>,
    pub continue_session: bool,
    pub screen: Option<String>,
    pub directory: Option<String>,
    pub version: Option<String>,
}

pub async fn initial_session(client: &Client, args: &LaunchArgs) -> Result<Option<String>, String> {
    if let Some(session_id) = &args.session_id {
        return Ok(Some(session_id.clone()));
    }
    if !args.continue_session {
        return Ok(None);
    }
    let sandbox = Sandbox::from_args(args)?.is_some();
    let page = client
        .sessions(&SessionListQuery {
            limit: Some(1),
            order: Some(Order::Desc),
            tree: !sandbox,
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
        Effect::FetchSessions { usage_limit } => match client
            .sessions(&SessionListQuery {
                usage_limit: Some(usage_limit),
                order: Some(Order::Desc),
                tree: true,
                ..SessionListQuery::default()
            })
            .await
        {
            Ok(page) => Msg::SessionsLoaded(page.data),
            Err(error) => catalog_failed(CatalogPart::Sessions, error),
        },
        Effect::FetchSession { session_id } => client.session(&session_id).await.map_or_else(
            |error| session_failed(session_id, error.to_string()),
            |info| Msg::SessionLoaded(Box::new(info)),
        ),
        Effect::FetchActive { generation } => {
            client
                .active_sessions()
                .await
                .map_or(Msg::ActionCompleted, |sessions| Msg::ActiveLoaded {
                    sessions,
                    generation,
                })
        }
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
                Err(error) => return session_failed(session_id, error.to_string()),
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
        Effect::AdmitPrompt {
            intent,
            client_id,
            prompt_id,
            session_id,
            text,
            files,
        } => {
            let local: Result<Vec<PromptFile>, String> = files
                .iter()
                .map(|file| {
                    PromptFile::local(&file.absolute, &file.path, file.start, file.end)
                        .ok_or_else(|| format!("cannot attach {}", file.path))
                })
                .collect();
            let files = match local {
                Ok(files) => files,
                Err(reason) => return Msg::PromptRejected { client_id, reason },
            };
            let request = PromptRequest {
                files,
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
                Ok(_) => Msg::PromptRejected {
                    client_id,
                    reason: "the prompt was admitted under a different id".to_string(),
                },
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
            .map_or_else(
                |error| session_failed(session_id, error.to_string()),
                |()| Msg::ActionCompleted,
            ),
        Effect::RunShell {
            session_id,
            command,
            background,
            queued,
        } => Msg::ShellFinished {
            result: client
                .user_shell(&session_id, &command, background)
                .await
                .map_err(|error| error.to_string()),
            session_id,
            queued,
        },
        Effect::Interrupt { session_id } => client.interrupt(&session_id).await.map_or_else(
            |error| session_failed(session_id, error.to_string()),
            |_| Msg::ActionCompleted,
        ),
        Effect::UpdateSession {
            session_id,
            title,
            metadata,
        } => match client
            .update_session(&session_id, &SessionUpdate { title, metadata })
            .await
        {
            Ok(()) => Msg::SessionPatched { session_id },
            Err(error) => session_failed(session_id, error.to_string()),
        },
        Effect::Compact { session_id } => client.compact(&session_id).await.map_or_else(
            |error| session_failed(session_id, error.to_string()),
            |()| Msg::ActionCompleted,
        ),
        Effect::RetryNow { session_id } => Msg::RetryFinished {
            result: client
                .retry(&session_id)
                .await
                .map(|response| response.retried)
                .map_err(|error| error.to_string()),
            session_id,
        },
        Effect::FetchDiff { session_id } => match client.session_diff(&session_id).await {
            Ok(files) => Msg::DiffLoaded {
                session_id,
                text: plasma_tui_core::report::diff(&files),
            },
            Err(error) => session_failed(session_id, error.to_string()),
        },
        Effect::MoveSession {
            session_id,
            directory,
        } => match expand_dir(&directory, |k| std::env::var(k).ok()) {
            Ok(directory) => match client.move_session(&session_id, &directory).await {
                Ok(()) => Msg::SessionPatched { session_id },
                Err(error) => session_failed(session_id, error.to_string()),
            },
            Err(error) => session_failed(session_id, error),
        },
        Effect::FetchModels => client.models(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Models, error),
            Msg::ModelsLoaded,
        ),
        Effect::FetchAgents => client.agents(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Agents, error),
            Msg::AgentsLoaded,
        ),
        Effect::FetchCommands => client.commands(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Commands, error),
            Msg::CommandsLoaded,
        ),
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
        Effect::FetchLocation => client
            .location(location)
            .await
            .map_or_else(read_failed, |info| Msg::LocationLoaded(Box::new(info))),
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
        Effect::FetchConfig => client
            .config(location)
            .await
            .map_or_else(read_failed, Msg::ConfigLoaded),
        Effect::FetchVcs => Msg::VcsLoaded {
            branch: client
                .vcs(location)
                .await
                .ok()
                .and_then(|info| info.branch.current),
        },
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
        Effect::FetchSkills => client.skills(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Skills, error),
            Msg::SkillsLoaded,
        ),
        Effect::FetchSkillSettings => client
            .skill_settings()
            .await
            .map_or_else(read_failed, Msg::SkillSettingsLoaded),
        Effect::SetSkillSettings(patch) => Msg::SkillSettingsSaved(
            client
                .set_skill_settings(&patch)
                .await
                .map_err(|e| e.to_string()),
        ),
        Effect::SetCompactionAt(at) => Msg::CompactionAtSaved(
            client
                .set_compaction_at(at)
                .await
                .map(|s| s.at)
                .map_err(|e| e.to_string()),
        ),
        Effect::SetResourceSettings(patch) => Msg::ResourceSettingsSaved(
            client
                .set_resource_settings(&patch)
                .await
                .map_err(|e| e.to_string()),
        ),
        Effect::FetchMcp => client.mcp_servers(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Mcp, error),
            Msg::McpLoaded,
        ),
        Effect::FetchMcpConfig { name } => client.mcp_config(&name, location).await.map_or_else(
            |error| Msg::ManageFailed {
                message: error.to_string(),
            },
            Msg::McpConfigLoaded,
        ),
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
        Effect::ToggleMcp { name, connect } => client
            .mcp_connect(location, &name, connect)
            .await
            .map_or_else(|error| failed(error.to_string()), |()| Msg::McpChanged),
        Effect::FetchIntegrations => client.integrations(location).await.map_or_else(
            |error| catalog_failed(CatalogPart::Integrations, error),
            Msg::IntegrationsLoaded,
        ),
        Effect::ConnectKey { integration, key } => client
            .connect_key(location, &integration, &key)
            .await
            .map_or_else(
                |error| Msg::ManageFailed {
                    message: error.to_string(),
                },
                |()| Msg::IntegrationConnected { integration },
            ),
        Effect::ConnectCustom {
            name,
            base_url,
            key,
            wire,
        } => client
            .connect_custom(location, &name, &base_url, key.as_deref(), wire.as_deref())
            .await
            .map_or_else(
                |error| Msg::ManageFailed {
                    message: error.to_string(),
                },
                |()| Msg::IntegrationConnected { integration: name },
            ),
        Effect::FetchForms {
            session_id,
            generation,
        } => match client.forms(&session_id).await {
            Ok(forms) => Msg::FormsLoaded {
                session_id,
                forms,
                generation,
            },
            Err(_) => Msg::QueueReadFailed {
                session_id,
                generation,
            },
        },
        Effect::ReplyForm {
            session_id,
            form_id,
            answer,
        } => match client.reply_question(&form_id, answer).await {
            Ok(()) => Msg::FormSettled {
                form_id,
                cancelled: false,
            },
            Err(error) => Msg::FormFailed {
                form_id,
                session_id,
                message: error.to_string(),
            },
        },
        Effect::CancelForm {
            session_id,
            form_id,
        } => match client.cancel_question(&form_id).await {
            Ok(()) => Msg::FormSettled {
                form_id,
                cancelled: true,
            },
            Err(error) => Msg::FormFailed {
                form_id,
                session_id,
                message: error.to_string(),
            },
        },
        Effect::FetchQuestions { generation } => match client.questions().await {
            Ok(questions) => Msg::QuestionsLoaded {
                generation,
                questions,
            },
            Err(_) => Msg::ActionCompleted,
        },
        Effect::FetchTasks { session_id } => match client.tasks(&session_id).await {
            Ok(tasks) => Msg::TasksLoaded { session_id, tasks },
            Err(error) => session_failed(session_id, error.to_string()),
        },
        Effect::CancelTasks { task_ids } => {
            let mut first = None;
            for task_id in task_ids {
                if let Err(error) = client.cancel_task(&task_id).await {
                    first.get_or_insert(error.to_string());
                }
            }
            first.map_or(Msg::ActionCompleted, failed)
        }
        Effect::RestartTask { task_id } => client
            .restart_task(&task_id)
            .await
            .map_or_else(|error| failed(error.to_string()), |_| Msg::ActionCompleted),
        Effect::SetScreen { .. } | Effect::Quit | Effect::PersistSettings { .. } => {
            Msg::ActionCompleted
        }
    }
}

const FIND_LIMIT: u32 = 1_000;

pub fn coalesce_key(effect: &Effect) -> Option<String> {
    match effect {
        Effect::FetchModels => Some("models".to_owned()),
        Effect::FetchMcp => Some("mcp".to_owned()),
        Effect::FetchTasks { session_id } => Some(format!("tasks:{session_id}")),
        _ => None,
    }
}

#[cfg(test)]
#[test]
fn model_and_mcp_refreshes_share_one_in_flight_slot_each() {
    let models = coalesce_key(&Effect::FetchModels);
    let mcp = coalesce_key(&Effect::FetchMcp);
    assert!(models.is_some() && mcp.is_some());
    assert_ne!(models, mcp);
    assert!(!is_ordered(&Effect::FetchModels));
    assert!(!is_ordered(&Effect::FetchMcp));
}

pub fn is_ordered(effect: &Effect) -> bool {
    !matches!(
        effect,
        Effect::FetchSessions { .. }
            | Effect::FetchSession { .. }
            | Effect::FetchMessages { .. }
            | Effect::FetchActive { .. }
            | Effect::FindFiles { .. }
            | Effect::FetchForms { .. }
            | Effect::FetchQuestions { .. }
            | Effect::FetchTasks { .. }
            | Effect::FetchLocation
            | Effect::FetchModelSelection
            | Effect::FetchConfig
            | Effect::FetchVcs
            | Effect::FetchModels
            | Effect::FetchAgents
            | Effect::FetchCommands
            | Effect::Interrupt { .. }
            | Effect::CancelTasks { .. }
            | Effect::RestartTask { .. }
            | Effect::RunShell { .. }
            | Effect::SetScreen { .. }
            | Effect::Quit
            | Effect::PersistSettings { .. }
            | Effect::FetchSkills
            | Effect::FetchSkillSettings
            | Effect::FetchMcp
            | Effect::FetchMcpConfig { .. }
            | Effect::FetchIntegrations
            | Effect::FetchDiff { .. }
    )
}

pub fn is_mcp_action(effect: &Effect) -> bool {
    matches!(
        effect,
        Effect::SaveMcp { .. }
            | Effect::RemoveMcp { .. }
            | Effect::LoginMcp { .. }
            | Effect::LogoutMcp { .. }
            | Effect::ToggleMcp { .. }
    )
}

pub fn expand_dir(dir: &str, var: impl Fn(&str) -> Option<String>) -> Result<String, String> {
    let home = || {
        var("HOME")
            .filter(|v| !v.is_empty())
            .or_else(|| var("USERPROFILE").filter(|v| !v.is_empty() && cfg!(windows)))
            .ok_or_else(|| "HOME is not set".to_string())
    };
    let (mut out, rest) = match dir.strip_prefix('~') {
        Some("") => return home(),
        Some(rest) if rest.starts_with(['/', '\\']) => (home()?, rest),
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

fn session_failed(session_id: String, message: String) -> Msg {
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

fn catalog_failed(part: CatalogPart, error: plasma_protocol::Error) -> Msg {
    Msg::CatalogFailed {
        part,
        error: error.to_string(),
    }
}

pub fn resume_line(id: &str, color: bool) -> String {
    let id = crate::sanitise::one_line(id);
    let line = format!("plasma -s {}", shell_word(&id));
    if color {
        format!("\x1b[36m{line}\x1b[0m")
    } else {
        line
    }
}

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
