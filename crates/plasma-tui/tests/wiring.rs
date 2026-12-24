use plasma_protocol::{Client, LocationQuery};
use plasma_tui::wiring::{LaunchArgs, execute, initial_session, prompt_id};
use plasma_tui_core::{Effect, Msg};
use serde_json::{Value, json};
use std::error::Error;

#[path = "support/local_backend.rs"]
mod local_backend;
use local_backend::RecordingBackend;

type Test = Result<(), Box<dyn Error>>;

fn backend(bodies: Vec<Value>) -> (Client, RecordingBackend) {
    RecordingBackend::new(bodies.into_iter().map(Ok))
}

fn rejected(message: &str) -> plasma_protocol::Error {
    plasma_protocol::Error::Invalid(message.into())
}

fn session(directory: &str) -> Value {
    json!({
        "data": {
            "id": "ses_new",
            "projectID": "proj_1",
            "cost": 0.0,
            "tokens": { "input": 0.0, "output": 0.0, "reasoning": 0.0, "cache": { "read": 0.0, "write": 0.0 } },
            "time": { "created": 1.0, "updated": 1.0 },
            "location": { "directory": directory }
        }
    })
}

fn admitted(id: &str) -> Value {
    json!({
        "data": {
            "id": id,
            "sessionID": "ses_new",
            "time": { "created": 2.0 },
            "type": "user",
            "payload": { "text": "hello", "files": [], "agents": [], "skills": [] },
            "delivery": "steer"
        }
    })
}

#[tokio::test]
async fn create_session_posts_the_directory_agent_and_model_and_omits_an_unknown_directory() -> Test
{
    let (client, recording) = backend(vec![session("/work/app"), session("/srv"), session("/srv")]);
    let create = |agent: Option<&str>| Effect::CreateSession {
        text: "hello".to_string(),
        agent: agent.map(str::to_string),
        model: agent.map(|_| plasma_protocol::ModelRef {
            id: "m".to_string(),
            provider_id: "p".to_string(),
            variant: None,
        }),
    };
    let msg = execute(
        &client,
        Some(&LocationQuery::directory("/work/app")),
        create(Some("plan")),
    )
    .await;
    let Msg::SessionCreated { info, text } = msg else {
        return Err(format!("expected SessionCreated, got {msg:?}").into());
    };
    assert_eq!((info.id.as_str(), text.as_str()), ("ses_new", "hello"));
    for location in [None, Some(LocationQuery::new())] {
        execute(&client, location.as_ref(), create(None)).await;
    }
    let requests = recording.finish();
    assert_eq!(requests[0].operation, "session.create");
    assert!(requests[0].params.is_empty());
    assert_eq!(
        requests[0].body,
        json!({
            "location": { "directory": "/work/app" },
            "agent": "plan",
            "model": { "id": "m", "providerID": "p" }
        })
    );
    assert_eq!(
        requests[1].body,
        json!({}),
        "no empty directory may be sent"
    );
    assert_eq!(requests[2].body, json!({}));
    Ok(())
}

#[tokio::test]
async fn admission_sends_a_branded_stable_id_and_picked_files_as_uris() -> Test {
    let id = prompt_id("local-1");
    assert!(id.starts_with("msg_"), "the server requires ^msg_: {id}");
    assert_ne!(id, "msg_local-1", "ids must not repeat across processes");
    assert_ne!(prompt_id("local-2"), id);
    let (client, recording) = backend(vec![admitted(&id), admitted(&id)]);
    let (path, uri) = if cfg!(windows) {
        (
            "C:/work/my proj/src/main.rs",
            "file:///C:/work/my%20proj/src/main.rs",
        )
    } else {
        (
            "/work/my proj/src/main.rs",
            "file:///work/my%20proj/src/main.rs",
        )
    };
    let files = vec![plasma_tui_core::AttachedFile {
        path: "src/main.rs".to_string(),
        absolute: path.to_owned(),
        start: 5,
        end: 17,
    }];
    for (intent, files) in [
        (plasma_protocol::InputIntent::Steer, Vec::new()),
        (plasma_protocol::InputIntent::Queue, files),
    ] {
        let msg = execute(
            &client,
            None,
            Effect::AdmitPrompt {
                client_id: "local-1".to_string(),
                prompt_id: id.clone(),
                intent,
                session_id: "ses_new".to_string(),
                text: "read @src/main.rs please".to_string(),
                files,
            },
        )
        .await;
        assert!(
            matches!(&msg, Msg::PromptAdmitted { client_id, .. } if client_id == "local-1"),
            "{msg:?}"
        );
    }
    let requests = recording.finish();
    for request in &requests {
        assert_eq!(request.operation, "session.prompt");
        assert_eq!(request.params, ["ses_new"]);
        assert_eq!(request.body["id"], Value::String(id.clone()));
        assert!(request.body.get("resume").is_none());
    }
    assert_eq!(requests[0].body["delivery"], "steer");
    assert_eq!(requests[1].body["delivery"], "queue");
    assert!(
        requests[0].body.get("files").is_none(),
        "no empty file list is sent"
    );
    assert_eq!(
        requests[1].body["files"],
        json!([{
            "uri": uri,
            "name": "src/main.rs",
            "mention": { "start": 5, "end": 17, "text": "@src/main.rs" }
        }])
    );
    Ok(())
}

fn admit_original() -> Effect {
    Effect::AdmitPrompt {
        client_id: "local_original".into(),
        prompt_id: "msg_original".into(),
        intent: plasma_protocol::InputIntent::Queue,
        session_id: "ses_new".into(),
        text: "preserve this submission".into(),
        files: Vec::new(),
    }
}

#[tokio::test]
async fn mismatched_admission_rejects_the_original_submission() -> Test {
    let mut wrong_session = admitted("msg_original");
    wrong_session["data"]["sessionID"] = json!("ses_other");
    let (client, recording) = backend(vec![wrong_session, admitted("msg_other")]);
    for _ in 0..2 {
        let msg = execute(&client, None, admit_original()).await;
        assert!(
            matches!(&msg, Msg::PromptRejected { client_id, .. } if client_id == "local_original"),
            "{msg:?}"
        );
    }
    recording.finish();
    Ok(())
}

#[tokio::test]
async fn failed_admission_rejects_instead_of_hanging() -> Test {
    for (error, expected) in [
        (
            plasma_protocol::Error::Conflict("prompt queue is full".into()),
            "prompt queue is full",
        ),
        (
            plasma_protocol::Error::Retryable("kernel busy".into()),
            "kernel busy",
        ),
        (
            plasma_protocol::Error::Malformed("bad ack".into()),
            "bad ack",
        ),
        (rejected("no such model"), "no such model"),
    ] {
        let (client, recording) = RecordingBackend::new([Err(error)]);
        let msg = execute(&client, None, admit_original()).await;
        assert!(
            matches!(&msg, Msg::PromptRejected { client_id, reason } if client_id == "local_original" && reason == expected),
            "{msg:?}"
        );
        let requests = recording.finish();
        assert_eq!(requests[0].operation, "session.prompt");
        assert_eq!(requests[0].params, ["ses_new"]);
    }
    Ok(())
}

#[tokio::test]
async fn a_failed_reply_names_the_session_that_asked() -> Test {
    for effect in [
        Effect::ReplyForm {
            session_id: "ses_child".into(),
            form_id: "frm_1".into(),
            answer: Default::default(),
        },
        Effect::CancelForm {
            session_id: "ses_child".into(),
            form_id: "frm_1".into(),
        },
    ] {
        let (client, recording) = RecordingBackend::new([Err(rejected("rejected"))]);
        let msg = execute(&client, None, effect).await;
        assert!(
            matches!(&msg, Msg::FormFailed { session_id: id, form_id, .. } if id == "ses_child" && form_id == "frm_1"),
            "{msg:?}"
        );
        recording.finish();
    }
    Ok(())
}

#[test]
fn mutations_are_ordered_and_reads_interrupts_and_local_effects_are_not() {
    use plasma_tui::wiring::{is_mcp_action, is_ordered};
    use plasma_tui_core::manage::McpSave;
    let ses = || "ses_1".to_string();
    let name = || "gh".to_string();
    for effect in [
        Effect::CreateSession {
            text: "first".to_string(),
            agent: None,
            model: None,
        },
        Effect::ReplyForm {
            session_id: ses(),
            form_id: "frm_1".to_string(),
            answer: Default::default(),
        },
        Effect::UpdateSession {
            session_id: ses(),
            title: None,
            metadata: None,
        },
    ] {
        assert!(is_ordered(&effect), "{effect:?}");
        assert!(!is_mcp_action(&effect), "{effect:?}");
    }
    for effect in [
        Effect::SaveMcp {
            save: McpSave {
                name: name(),
                edit: false,
                layer: None,
                url: Some("https://g.test/mcp".to_string()),
                command: None,
                args: Vec::new(),
                env: Vec::new(),
                headers: Vec::new(),
            },
        },
        Effect::RemoveMcp { name: name() },
        Effect::LoginMcp { name: name() },
        Effect::LogoutMcp { name: name() },
        Effect::ToggleMcp {
            name: name(),
            connect: true,
        },
    ] {
        assert!(is_ordered(&effect), "{effect:?}");
        assert!(is_mcp_action(&effect), "{effect:?}");
    }
    for effect in [
        Effect::FetchActive { generation: 1 },
        Effect::Interrupt { session_id: ses() },
        Effect::RunShell {
            session_id: ses(),
            command: "cargo test".to_string(),
            background: false,
            queued: None,
        },
        Effect::SetScreen { mode: None },
        Effect::Quit,
        Effect::FetchSkills,
    ] {
        assert!(!is_ordered(&effect), "{effect:?}");
    }
}

#[tokio::test]
async fn find_files_reads_ranked_entries_for_the_location() -> Test {
    let (client, recording) = backend(vec![json!({
        "location": { "directory": "/work/proj" },
        "data": [{ "path": "src/main.rs", "type": "file" }]
    })]);
    let msg = execute(
        &client,
        Some(&LocationQuery::directory("/work/proj".to_string())),
        Effect::FindFiles {
            query: "src/ma".to_string(),
        },
    )
    .await;
    let Msg::FilesFound {
        query,
        directory,
        entries,
    } = msg
    else {
        return Err(format!("expected FilesFound, got {msg:?}").into());
    };
    assert_eq!(query, "src/ma");
    assert_eq!(directory, "/work/proj");
    assert_eq!(entries.len(), 1);
    let requests = recording.finish();
    let call = requests.first().ok_or("no call")?;
    assert_eq!(call.operation, "fs.find");
    assert_eq!(
        call.query,
        [
            ("location[directory]".into(), "/work/proj".into()),
            ("query".into(), "src ma".into()),
            ("limit".into(), "1000".into()),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn a_picked_question_answer_posts_a_form_reply_with_selected_values() -> Test {
    use plasma_tui_core::{AppState, update};
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    let pending = serde_json::from_value(json!({
        "id": "frm_q",
        "sessionID": "ses_1",
        "title": "Questions",
        "fields": [
            {
                "type": "string", "key": "q0", "title": "Plan", "custom": true,
                "options": [{ "value": "Small", "label": "Small" }, { "value": "Large", "label": "Large" }]
            },
            {
                "type": "multiselect", "key": "q1", "title": "Areas", "custom": true,
                "options": [{ "value": "core", "label": "core" }, { "value": "tui", "label": "tui" }]
            }
        ]
    }))?;
    let generation = state.requests.generation();
    update(
        &mut state,
        Msg::FormsLoaded {
            generation,
            session_id: "ses_1".to_string(),
            forms: vec![pending],
        },
    );
    state.requests.toggle_form("frm_q");
    state.requests.toggle_form("frm_q");
    state.requests.focus_form("frm_q", 1);
    state.requests.move_form_option("frm_q", 1);
    state.requests.toggle_form("frm_q");
    let effects = update(
        &mut state,
        Msg::ReplyForm {
            form_id: "frm_q".to_string(),
        },
    );
    let [effect] = <[Effect; 1]>::try_from(effects).map_err(|_| "one reply effect")?;

    let (client, recording) = backend(vec![Value::Null]);
    let msg = execute(&client, None, effect).await;
    assert!(
        matches!(&msg, Msg::FormSettled { form_id, cancelled: false } if form_id == "frm_q"),
        "{msg:?}"
    );
    let requests = recording.finish();
    assert_eq!(requests[0].operation, "question.reply");
    assert_eq!(requests[0].params, ["frm_q"]);
    assert_eq!(
        requests[0].body,
        json!({ "answer": { "q0": "Large", "q1": ["tui"] } })
    );
    Ok(())
}

#[tokio::test]
async fn session_effects_reach_their_routes_and_answer() -> Test {
    let (client, recording) = backend(vec![
        Value::Null,
        json!({ "data": [
            { "file": "src/lib.rs", "patch": "", "additions": 3, "deletions": 1, "status": "modified" }
        ] }),
    ]);
    let ses = || "ses_1".to_string();
    let mut msgs = Vec::new();
    for effect in [
        Effect::UpdateSession {
            session_id: ses(),
            title: None,
            metadata: Some(json!({ "goal": { "text": "ship", "status": "active" } })),
        },
        Effect::FetchDiff { session_id: ses() },
    ] {
        msgs.push(execute(&client, None, effect).await);
    }
    assert!(matches!(&msgs[0], Msg::SessionPatched { session_id } if session_id == "ses_1"));
    let diffs: Vec<(&str, &str)> = msgs[1..]
        .iter()
        .filter_map(|msg| match msg {
            Msg::DiffLoaded { session_id, text } => Some((session_id.as_str(), text.as_str())),
            _ => None,
        })
        .collect();
    assert_eq!(
        diffs,
        [("ses_1", "1 file changed, +3 -1\n  M src/lib.rs +3 -1")]
    );
    let requests = recording.finish();
    let operations: Vec<_> = requests.iter().map(|call| call.operation).collect();
    assert_eq!(operations, ["session.update", "session.diff"]);
    assert!(
        requests
            .iter()
            .all(|call| call.params.first().is_some_and(|id| id == "ses_1"))
    );
    assert_eq!(
        requests[0].body,
        json!({ "metadata": { "goal": { "text": "ship", "status": "active" } } }),
        "an unchanged title is not sent"
    );
    Ok(())
}

#[tokio::test]
async fn cd_reaches_the_move_and_location_routes() -> Test {
    let (client, recording) = backend(vec![
        Value::Null,
        json!({
            "directory": "/work/other",
            "project": { "id": "prj_1", "directory": "/work", "canonical": "/work" }
        }),
    ]);
    let location = LocationQuery::directory("/work/proj".to_string());
    let mut msgs = Vec::new();
    for effect in [
        Effect::MoveSession {
            session_id: "ses_1".to_string(),
            directory: "../other".to_string(),
        },
        Effect::ChangeLocation {
            directory: "/work/other".to_string(),
        },
    ] {
        msgs.push(execute(&client, Some(&location), effect).await);
    }
    assert!(matches!(&msgs[0], Msg::SessionPatched { .. }), "{msgs:?}");
    assert!(
        matches!(&msgs[1], Msg::LocationLoaded(info) if info.directory == "/work/other"),
        "{msgs:?}"
    );
    let requests = recording.finish();
    assert_eq!(requests[0].operation, "session.move");
    assert_eq!(requests[0].params, ["ses_1"]);
    assert_eq!(requests[0].body, json!({ "directory": "../other" }));
    assert_eq!(requests[1].operation, "location.get");
    assert_eq!(
        requests[1].query,
        [("location[directory]".into(), "/work/other".into())]
    );
    Ok(())
}

#[test]
fn shell_word_leaves_plain_ids_and_quotes_the_rest() {
    use plasma_tui::wiring::{resume_line, shell_word};
    let id = "3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f";
    assert_eq!(shell_word("ses_01HZX-a.b:c"), "ses_01HZX-a.b:c");
    assert_eq!(shell_word("it's"), "'it'\\''s'");
    assert_eq!(shell_word(""), "''");
    assert_eq!(resume_line(id, false), format!("plasma -s {id}"));
}

#[test]
fn cd_expands_a_leading_tilde_and_shell_variables() {
    use plasma_tui::wiring::expand_dir;
    let var = |k: &str| match k {
        "HOME" => Some("/home/u".to_string()),
        "WORK" => Some("/srv/work".to_string()),
        _ => None,
    };
    for (input, expanded) in [
        ("~/repos", "/home/u/repos"),
        ("${WORK}/x-$HOME", "/srv/work/x-/home/u"),
        ("~bob", "~bob"),
        ("a$", "a$"),
    ] {
        assert_eq!(expand_dir(input, var).as_deref(), Ok(expanded), "{input}");
    }
    assert!(expand_dir("$NOPE/x", var).is_err_and(|e| e.contains("$NOPE")));
}

enum Want {
    Quiet,
    Failed,
    Queue,
}

async fn settles(client: &Client, reads: Vec<(Effect, Want)>) -> Test {
    for (effect, want) in reads {
        let name = format!("{effect:?}");
        let msg = execute(client, None, effect).await;
        let settled = match (&msg, &want) {
            (Msg::ActionCompleted, Want::Quiet) => true,
            (Msg::ActionFailed { session_id, .. }, Want::Failed) => {
                session_id.as_deref() == Some("ses_1")
            }
            (
                Msg::QueueReadFailed {
                    session_id,
                    generation: 0,
                },
                Want::Queue,
            ) => session_id == "ses_1",
            _ => false,
        };
        assert!(settled, "{name} produced {msg:?}");
    }
    Ok(())
}

fn background_reads() -> Vec<(Effect, Want)> {
    let sid = || "ses_1".to_string();
    vec![
        (Effect::FetchSession { session_id: sid() }, Want::Failed),
        (
            Effect::FetchMessages {
                session_id: sid(),
                limit: 10,
                cursor: None,
                generation: 0,
            },
            Want::Failed,
        ),
        (
            Effect::FetchForms {
                session_id: sid(),
                generation: 0,
            },
            Want::Queue,
        ),
        (Effect::FetchTasks { session_id: sid() }, Want::Failed),
        (Effect::FetchActive { generation: 0 }, Want::Quiet),
    ]
}

#[tokio::test]
async fn retryable_background_reads_surface_errors_without_reconnect() -> Test {
    let mut reads = background_reads();
    reads.extend([
        (Effect::FetchLocation, Want::Quiet),
        (Effect::FetchConfig, Want::Quiet),
        (Effect::FetchSkillSettings, Want::Quiet),
    ]);
    let (client, recording) = RecordingBackend::new(
        reads
            .iter()
            .map(|_| Err(plasma_protocol::Error::Retryable("temporarily busy".into()))),
    );
    settles(&client, reads).await?;
    assert_eq!(recording.finish().len(), 8);
    Ok(())
}

#[tokio::test]
async fn rejected_background_reads_surface_errors() -> Test {
    let (client, recording) = RecordingBackend::new((0..5).map(|_| Err(rejected("no"))));
    settles(&client, background_reads()).await?;
    assert_eq!(recording.finish().len(), 5);
    Ok(())
}

#[tokio::test]
async fn a_failed_action_names_its_session_and_a_global_one_names_none() -> Test {
    let sid = || "ses_1".to_string();
    let moved = |directory: &str| Effect::MoveSession {
        session_id: sid(),
        directory: directory.to_string(),
    };
    let actions = [
        Effect::RunCommand {
            session_id: sid(),
            name: "review".to_string(),
            text: String::new(),
        },
        Effect::RunShell {
            session_id: sid(),
            command: "make".to_string(),
            background: false,
            queued: None,
        },
        Effect::Interrupt { session_id: sid() },
        Effect::UpdateSession {
            session_id: sid(),
            title: None,
            metadata: None,
        },
        Effect::Compact { session_id: sid() },
        Effect::FetchDiff { session_id: sid() },
        moved("/work/other"),
        moved("$PLASMA_NO_SUCH_DIR/x"),
    ];
    let globals = [
        Effect::ToggleMcp {
            name: "files".to_string(),
            connect: true,
        },
        Effect::ChangeLocation {
            directory: "$PLASMA_NO_SUCH_DIR/x".to_string(),
        },
    ];
    let (client, recording) = RecordingBackend::new((0..8).map(|_| Err(rejected("no"))));
    for (effects, want) in [(actions.to_vec(), Some("ses_1")), (globals.to_vec(), None)] {
        for effect in effects {
            let name = format!("{effect:?}");
            let msg = execute(&client, None, effect).await;
            let named = match &msg {
                Msg::ActionFailed { session_id, .. } => session_id.as_deref(),
                Msg::ShellFinished {
                    session_id,
                    result: Err(_),
                    ..
                } => Some(session_id.as_str()),
                _ => return Err(format!("{name} produced {msg:?}").into()),
            };
            assert_eq!(named, want, "{name}");
        }
    }
    assert_eq!(recording.finish().len(), 8);
    Ok(())
}

#[tokio::test]
async fn a_rejected_setting_comes_back_as_its_own_reply() -> Test {
    let (client, _) = RecordingBackend::new((0..3).map(|_| Err(rejected("read-only"))));
    assert!(matches!(
        execute(&client, None, Effect::SetCompactionAt(75)).await,
        Msg::CompactionAtSaved(Err(error)) if error.contains("read-only")
    ));
    assert!(matches!(
        execute(&client, None, Effect::SetSkillSettings(Default::default())).await,
        Msg::SkillSettingsSaved(Err(error)) if error.contains("read-only")
    ));
    assert!(matches!(
        execute(&client, None, Effect::SetResourceSettings(Default::default())).await,
        Msg::ResourceSettingsSaved(Err(error)) if error.contains("read-only")
    ));
    Ok(())
}

#[test]
fn resume_line_sanitises_control_bidi_and_newline_bytes() {
    use plasma_tui::sanitise::is_clean;
    let dirty = "ses_1\x1b[31m\u{202e}\nrm -rf\t/tmp";
    let line = plasma_tui::wiring::resume_line(dirty, false);
    assert!(is_clean(&line), "resume_line leaked controls: {line:?}");
    assert!(!line.contains('\x1b') && !line.contains('\u{202e}'));
    assert!(!line.contains('\n') && !line.contains('\t'));
    assert!(line.contains("ses_1 rm -rf /tmp"), "{line:?}");

    let colored = plasma_tui::wiring::resume_line(dirty, true);
    assert!(colored.contains("ses_1 rm -rf /tmp"), "{colored:?}");
    assert!(!colored.contains('\u{202e}') && !colored.contains('\n') && !colored.contains('\t'));
}

#[tokio::test]
async fn grouped_execute_subsystems_dispatch_sessions_config_integrations_and_requests() -> Test {
    let (client, recording) = backend(vec![
        json!({ "data": [], "cursor": {} }),
        json!({ "data": [] }),
        json!({ "at": 75 }),
        json!({ "data": [] }),
        json!({ "data": [] }),
        json!({ "data": [] }),
        json!({ "data": [] }),
    ]);

    assert!(matches!(
        execute(&client, None, Effect::FetchSessions { usage_limit: 10 }).await,
        Msg::SessionsLoaded(sessions) if sessions.is_empty()
    ));
    assert!(matches!(
        execute(&client, None, Effect::FetchModels).await,
        Msg::ModelsLoaded(models) if models.is_empty()
    ));
    assert!(matches!(
        execute(&client, None, Effect::SetCompactionAt(75)).await,
        Msg::CompactionAtSaved(Ok(75))
    ));
    assert!(matches!(
        execute(&client, None, Effect::FetchMcp).await,
        Msg::McpLoaded(servers) if servers.is_empty()
    ));
    assert!(matches!(
        execute(&client, None, Effect::FetchIntegrations).await,
        Msg::IntegrationsLoaded(items) if items.is_empty()
    ));
    assert!(matches!(
        execute(&client, None, Effect::FetchQuestions {generation: 17}).await,
        Msg::QuestionsLoaded {generation: 17, questions} if questions.is_empty()
    ));
    assert!(matches!(
        execute(
            &client,
            None,
            Effect::FetchTasks {
                session_id: "ses_1".into(),
            }
        )
        .await,
        Msg::TasksLoaded { session_id, tasks } if session_id == "ses_1" && tasks.is_empty()
    ));

    let calls = recording.finish();
    assert!(calls[0].query.contains(&("usageLimit".into(), "10".into())));
    assert!(!calls[0].query.iter().any(|(key, _)| key == "limit"));
    let ops: Vec<&str> = calls.into_iter().map(|call| call.operation).collect();
    assert_eq!(
        ops,
        [
            "session.list",
            "model.list",
            "compaction.settings.set",
            "mcp.list",
            "integration.list",
            "question.list",
            "task.list",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn the_first_location_read_asks_for_the_launch_directory() -> Test {
    let (client, recording) = RecordingBackend::new([Ok(json!({
        "directory": "/work/launch",
        "project": { "id": "prj_1", "directory": "/work/launch", "canonical": "/work/launch" }
    }))]);
    let location = LocationQuery::directory("/work/launch");
    let msg = execute(&client, Some(&location), Effect::FetchLocation).await;
    assert!(matches!(msg, Msg::LocationLoaded(_)), "{msg:?}");
    let calls = recording.finish();
    assert_eq!(calls[0].operation, "location.get");
    assert!(calls[0].params.is_empty() && calls[0].body.is_null());
    assert_eq!(
        calls[0].query,
        [("location[directory]".into(), "/work/launch".into())]
    );
    Ok(())
}

#[tokio::test]
async fn a_plain_launch_opens_a_fresh_prompt_and_an_explicit_session_wins() -> Test {
    let (client, recording) = RecordingBackend::new([]);
    let args = LaunchArgs::default();
    assert_eq!(args.version, None);
    assert_eq!(initial_session(&client, &args).await?, None);
    let args = LaunchArgs {
        session_id: Some("ses_explicit".to_owned()),
        continue_session: true,
        ..args
    };
    assert_eq!(
        initial_session(&client, &args).await?.as_deref(),
        Some("ses_explicit")
    );
    assert!(recording.finish().is_empty());
    Ok(())
}

#[tokio::test]
async fn system_stats_join_the_backend_cpu_and_ram_with_real_disk_space() -> Test {
    let (client, recording) = backend(vec![json!({ "host_cpu_pct": 12, "host_mem_pct": 34 })]);
    let dir = tempfile::tempdir()?;
    let stats = plasma_tui::system_stats::sample(&client, dir.path()).await;
    assert_eq!(stats.cpu_percent, Some(12));
    assert_eq!(stats.memory_percent, Some(34));
    if cfg!(unix) {
        assert!(stats.disk_available.is_some());
        assert!(stats.disk_available <= stats.disk_total);
    }
    assert_eq!(recording.finish()[0].operation, "resources.status.get");
    Ok(())
}
