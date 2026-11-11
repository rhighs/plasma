//! The I/O edge against a real socket: the first prompt creates a session in
//! the requested directory, and admission sends a branded, stable prompt id.

use plasma_protocol::client::Client;
use plasma_protocol::{Endpoint, LocationQuery};
use plasma_tui::wiring::{execute, prompt_id};
use plasma_tui_core::{Effect, Msg};
use serde_json::{Value, json};
use std::error::Error;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::thread::JoinHandle;

type Test = Result<(), Box<dyn Error>>;

struct Recorded {
    line: String,
    body: Value,
}

type Served = (String, JoinHandle<Vec<Recorded>>);

/// Serve one canned JSON body per connection and record each request.
/// `Value::Null` answers with an empty `204`.
fn serve(bodies: Vec<Value>) -> Result<Served, Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let handle = std::thread::spawn(move || {
        bodies
            .into_iter()
            .filter_map(|body| {
                let (stream, _) = listener.accept().ok()?;
                let mut reader = BufReader::new(stream.try_clone().ok()?);
                let mut line = String::new();
                reader.read_line(&mut line).ok()?;
                let mut length = 0usize;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).ok()?;
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = header.split_once(':')
                        && name.eq_ignore_ascii_case("content-length")
                    {
                        length = value.trim().parse().ok()?;
                    }
                }
                let mut raw = vec![0; length];
                reader.read_exact(&mut raw).ok()?;
                let mut stream = stream;
                // A null body answers `204 No Content`, as the empty routes do.
                if body.is_null() {
                    write!(
                        stream,
                        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n"
                    )
                    .ok()?;
                } else {
                    let text = body.to_string();
                    write!(
                        stream,
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
                        text.len()
                    )
                    .ok()?;
                }
                stream.flush().ok()?;
                Some(Recorded {
                    line: line.trim().to_string(),
                    body: serde_json::from_slice(&raw).unwrap_or(Value::Null),
                })
            })
            .collect()
    });
    Ok((url, handle))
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

fn recorded(handle: JoinHandle<Vec<Recorded>>) -> Result<Vec<Recorded>, Box<dyn Error>> {
    handle.join().map_err(|_| "the test server panicked".into())
}

#[tokio::test]
async fn create_session_posts_the_requested_directory() -> Test {
    let (url, handle) = serve(vec![session("/work/app")])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        Some(&LocationQuery::directory("/work/app")),
        Effect::CreateSession {
            text: "hello".to_string(),
            agent: None,
            model: None,
        },
    )
    .await;
    let Msg::SessionCreated { info, text } = msg else {
        return Err(format!("expected SessionCreated, got {msg:?}").into());
    };
    assert_eq!(info.id, "ses_new");
    assert_eq!(text, "hello");
    let requests = recorded(handle)?;
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].line.starts_with("POST /api/session "),
        "{}",
        requests[0].line
    );
    assert_eq!(
        requests[0].body,
        json!({ "location": { "directory": "/work/app" } })
    );
    Ok(())
}

#[tokio::test]
async fn create_session_omits_an_unknown_directory() -> Test {
    let (url, handle) = serve(vec![session("/srv"), session("/srv")])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    for location in [None, Some(LocationQuery::new())] {
        let msg = execute(
            &client,
            location.as_ref(),
            Effect::CreateSession {
                text: "hello".to_string(),
                agent: None,
                model: None,
            },
        )
        .await;
        assert!(matches!(msg, Msg::SessionCreated { .. }), "{msg:?}");
    }
    let requests = recorded(handle)?;
    assert_eq!(requests.len(), 2);
    for request in requests {
        assert_eq!(request.body, json!({}), "no empty directory may be sent");
    }
    Ok(())
}

#[tokio::test]
async fn admission_sends_a_branded_id_that_is_stable_on_retry() -> Test {
    let id = prompt_id("local-1");
    let (url, handle) = serve(vec![admitted(&id), admitted(&id)])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    for _ in 0..2 {
        let msg = execute(
            &client,
            None,
            Effect::AdmitPrompt {
                client_id: "local-1".to_string(),
                prompt_id: id.clone(),
                session_id: "ses_new".to_string(),
                text: "hello".to_string(),
                files: Vec::new(),
                skills: Vec::new(),
            },
        )
        .await;
        assert!(
            matches!(&msg, Msg::PromptAdmitted { client_id, .. } if client_id == "local-1"),
            "{msg:?}"
        );
    }
    let requests = recorded(handle)?;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert!(
            request
                .line
                .starts_with("POST /api/session/ses_new/prompt "),
            "{}",
            request.line
        );
        assert_eq!(request.body["text"], "hello");
        assert_eq!(request.body["id"], Value::String(id.clone()));
        assert!(
            request.body.get("files").is_none(),
            "no empty file list is sent"
        );
    }
    assert!(id.starts_with("msg_"), "the server requires ^msg_: {id}");
    assert_ne!(id, "msg_local-1", "ids must not repeat across processes");
    assert_ne!(prompt_id("local-2"), id);
    Ok(())
}

#[test]
fn mutations_are_ordered_and_reads_and_interrupts_are_not() {
    use plasma_tui::wiring::is_ordered;
    let prompt = Effect::AdmitPrompt {
        client_id: "local-1".to_string(),
        prompt_id: prompt_id("local-1"),
        session_id: "ses_1".to_string(),
        text: "one".to_string(),
        files: Vec::new(),
        skills: Vec::new(),
    };
    assert!(is_ordered(&prompt));
    assert!(is_ordered(&Effect::CreateSession {
        text: "first".to_string(),
        agent: None,
        model: None,
    }));
    assert!(!is_ordered(&Effect::FetchMessages {
        session_id: "ses_1".to_string(),
        limit: 200,
        cursor: None,
        generation: 1,
    }));
    assert!(!is_ordered(&Effect::FetchActive { generation: 1 }));
    assert!(!is_ordered(&Effect::Interrupt {
        session_id: "ses_1".to_string()
    }));
    assert!(!is_ordered(&Effect::RunShell {
        session_id: "ses_1".to_string(),
        command: "cargo test".to_string(),
    }));
    assert!(is_ordered(&Effect::ReplyPermission {
        session_id: "ses_1".to_string(),
        request_id: "per_1".to_string(),
        decision: plasma_protocol::PermissionReply::Once,
    }));
}

#[tokio::test]
async fn a_picked_file_is_sent_as_a_file_uri_with_its_mention() -> Test {
    let id = prompt_id("local-9");
    let (url, handle) = serve(vec![admitted(&id)])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::AdmitPrompt {
            client_id: "local-9".to_string(),
            prompt_id: id.clone(),
            session_id: "ses_new".to_string(),
            text: "read @src/main.rs please".to_string(),
            files: vec![plasma_tui_core::AttachedFile {
                path: "src/main.rs".to_string(),
                absolute: "/work/my proj/src/main.rs".to_string(),
                start: 5,
                end: 17,
            }],
            skills: Vec::new(),
        },
    )
    .await;
    assert!(matches!(&msg, Msg::PromptAdmitted { .. }), "{msg:?}");
    let requests = recorded(handle)?;
    let files = &requests.first().ok_or("no request")?.body["files"];
    assert_eq!(
        files,
        &json!([{
            "uri": "file:///work/my%20proj/src/main.rs",
            "name": "src/main.rs",
            "mention": { "start": 5, "end": 17, "text": "@src/main.rs" }
        }])
    );
    Ok(())
}

#[tokio::test]
async fn find_files_reads_ranked_entries_for_the_location() -> Test {
    let (url, handle) = serve(vec![json!({
        "location": { "directory": "/work/proj" },
        "data": [{ "path": "src/main.rs", "type": "file" }]
    })])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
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
    let requests = recorded(handle)?;
    let line = &requests.first().ok_or("no request")?.line;
    assert!(line.starts_with("GET /api/fs/find?"), "{line}");
    assert!(
        (line.contains("query=src%20ma&") || line.contains("query=src+ma&"))
            && line.contains("limit=1000"),
        "the server is asked for the paths every token matches, which the client ranks: {line}"
    );
    assert!(
        line.contains("location[directory]=%2Fwork%2Fproj")
            || line.contains("location%5Bdirectory%5D"),
        "{line}"
    );
    Ok(())
}

fn run(id: &str) -> Value {
    json!({
        "id": id,
        "sessionID": "ses_1",
        "workflow": "review",
        "source": "project",
        "status": "running",
        "time": { "created": 1.0, "updated": 1.0 }
    })
}

#[tokio::test]
async fn the_workflow_script_is_read_through_the_server_and_its_digest_starts_the_run() -> Test {
    let script = "export default async () => \"ok\"\n";
    let digest = plasma_tui_core::script_digest(script);
    let (url, handle) = serve(vec![
        json!({ "script": script, "digest": digest }),
        run("wfr_1"),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    // The location names a directory that does not exist here: the script must
    // come from the server, never from this client's disk.
    let location = LocationQuery::directory("/nonexistent/remote/project");
    let loaded = execute(
        &client,
        Some(&location),
        Effect::ReadWorkflowScript {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
        },
    )
    .await;
    let Msg::WorkflowScriptLoaded { script: read, .. } = loaded else {
        return Err(format!("expected the script, got {loaded:?}").into());
    };
    assert_eq!(read, script);
    let started = execute(
        &client,
        Some(&location),
        Effect::StartWorkflow {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input: None,
            digest: Some(plasma_tui_core::script_digest(&read)),
        },
    )
    .await;
    assert!(matches!(started, Msg::WorkflowStarted(_)), "{started:?}");
    let requests = recorded(handle)?;
    assert!(
        requests[0]
            .line
            .starts_with("GET /api/session/ses_1/workflow/definition/review/source"),
        "{}",
        requests[0].line
    );
    assert_eq!(requests[1].body["digest"], Value::String(digest));
    assert_eq!(requests[1].body["workflow"], "review");
    assert!(requests[1].body.get("script").is_none());
    Ok(())
}

#[test]
fn the_handshake_carries_the_screen_flag() -> Test {
    use plasma_tui::wiring::Handshake;
    use plasma_tui_core::ScreenMode;
    let handshake: Handshake = serde_json::from_value(json!({
        "version": 1,
        "clientVersion": "0.1.0",
        "endpoint": { "url": "http://127.0.0.1:4096" },
        "args": { "continue": false, "screen": "inline" }
    }))?;
    assert_eq!(
        handshake.args.screen.as_deref().and_then(ScreenMode::parse),
        Some(ScreenMode::Inline)
    );
    let plain: Handshake = serde_json::from_value(json!({
        "version": 1,
        "clientVersion": "0.1.0",
        "endpoint": { "url": "http://127.0.0.1:4096" },
        "args": { "continue": false }
    }))?;
    assert_eq!(plain.args.screen, None);
    assert_eq!(ScreenMode::default(), ScreenMode::Fullscreen);
    Ok(())
}

#[test]
fn a_screen_switch_never_reaches_the_server_queue() {
    assert!(!plasma_tui::wiring::is_ordered(&Effect::SetScreen {
        mode: None
    }));
}

/// The reload states `packages/cli/test/reload-state.test.ts` decodes with
/// the CLI's schema and hands back unchanged.
fn shared_reload_states() -> Result<Value, Box<dyn Error>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join("reload-states.json");
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

#[test]
fn the_reload_states_match_what_the_cli_schema_decodes() -> Test {
    use plasma_tui::wiring::{ReloadIntent, ReloadState};
    let states = shared_reload_states()?;
    assert_eq!(
        serde_json::to_value(ReloadState::session("ses_active"))?,
        states["session"]
    );
    assert_eq!(
        serde_json::to_value(ReloadState::home("/work/proj"))?,
        states["home"]
    );
    let launch: ReloadState = serde_json::from_value(states["launch"].clone())?;
    assert_eq!(launch.startup.prompt_id.as_deref(), Some("msg_1"));
    assert!(!launch.startup.route_consumed);
    let ReloadIntent::Home { location } = &launch.intent else {
        return Err(format!("expected a home intent, got {launch:?}").into());
    };
    assert_eq!(location.workspace_id.as_deref(), Some("wrk_1"));
    assert_eq!(serde_json::to_value(&launch)?, states["launch"]);
    Ok(())
}

#[tokio::test]
async fn a_relaunch_reopens_the_session_the_previous_client_recorded() -> Test {
    use plasma_tui::wiring::{Handshake, ReloadState, initial_session, write_reload_state};
    let directory = std::env::temp_dir().join(format!("plasma-reload-{}", std::process::id()));
    std::fs::create_dir_all(&directory)?;
    let file = directory.join("reload");
    write_reload_state(&file, Some(&ReloadState::session("ses_active")))?;
    let written: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
    std::fs::remove_dir_all(&directory)?;
    // The shape `packages/cli/src/reload-state.ts` decodes.
    assert_eq!(
        written,
        json!({
            "intent": { "type": "session", "sessionID": "ses_active" },
            "startup": { "routeConsumed": true, "promptConsumed": true }
        })
    );

    // The relaunched CLI clears the route and hands the state back.
    let handshake: Handshake = serde_json::from_value(json!({
        "version": 1,
        "clientVersion": "0.1.0",
        "endpoint": { "url": "http://127.0.0.1:9" },
        "args": { "continue": false },
        "initialState": written
    }))?;
    assert_eq!(
        handshake.initial_state,
        Some(ReloadState::session("ses_active"))
    );
    // Nothing listens on the endpoint: the session comes from the state alone.
    let client = Client::new(Endpoint::parse("http://127.0.0.1:9")?)?;
    assert_eq!(
        initial_session(&client, &handshake.args, handshake.initial_state.as_ref()).await?,
        Some("ses_active".to_string())
    );
    assert_eq!(
        initial_session(&client, &handshake.args, None).await?,
        None,
        "without the state a plain launch opens a fresh prompt"
    );
    let home: Handshake = serde_json::from_value(json!({
        "version": 1,
        "endpoint": { "url": "http://127.0.0.1:9" },
        "initialState": {
            "intent": { "type": "home", "location": { "directory": "/tmp/app" } },
            "startup": { "routeConsumed": true, "promptConsumed": true, "promptID": "msg_1" }
        }
    }))?;
    assert_eq!(
        initial_session(&client, &home.args, home.initial_state.as_ref()).await?,
        None
    );
    Ok(())
}

/// A minimal JSON Schema check for the committed OpenAPI components: `$ref`,
/// `type`, `properties`, `required`, `additionalProperties`, `items`, `enum`
/// and `anyOf`, which is all `Form.Reply` uses.
fn conforms(document: &Value, schema: &Value, value: &Value) -> Result<(), String> {
    if let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        let name = reference
            .strip_prefix("#/components/schemas/")
            .ok_or_else(|| format!("unsupported reference {reference}"))?;
        let target = document
            .pointer(&format!("/components/schemas/{name}"))
            .ok_or_else(|| format!("{name} is not in the document"))?;
        return conforms(document, target, value);
    }
    if let Some(choices) = schema.get("anyOf").and_then(Value::as_array) {
        return choices
            .iter()
            .any(|choice| conforms(document, choice, value).is_ok())
            .then_some(())
            .ok_or_else(|| format!("{value} matches no alternative of {schema}"));
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array)
        && !allowed.contains(value)
    {
        return Err(format!("{value} is not one of {allowed:?}"));
    }
    match schema.get("type").and_then(Value::as_str) {
        Some("string") if !value.is_string() => Err(format!("{value} is not a string")),
        Some("number") if !value.is_number() => Err(format!("{value} is not a number")),
        Some("boolean") if !value.is_boolean() => Err(format!("{value} is not a boolean")),
        Some("array") => {
            let items = value
                .as_array()
                .ok_or_else(|| format!("{value} is not an array"))?;
            let item = schema.get("items").cloned().unwrap_or(json!({}));
            items
                .iter()
                .try_for_each(|entry| conforms(document, &item, entry))
        }
        Some("object") => {
            let object = value
                .as_object()
                .ok_or_else(|| format!("{value} is not an object"))?;
            let properties = schema.get("properties").and_then(Value::as_object);
            for required in schema
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
            {
                if !object.contains_key(required) {
                    return Err(format!("{required} is required"));
                }
            }
            for (key, entry) in object {
                match properties.and_then(|properties| properties.get(key)) {
                    Some(property) => conforms(document, property, entry)?,
                    None => match schema.get("additionalProperties") {
                        Some(Value::Bool(false)) => {
                            return Err(format!("{key} is not allowed"));
                        }
                        Some(extra) if extra.is_object() => conforms(document, extra, entry)?,
                        _ => {}
                    },
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn openapi() -> Result<Value, Box<dyn Error>> {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../plasma-protocol/openapi.json");
    Ok(serde_json::from_str(&std::fs::read_to_string(path)?)?)
}

#[tokio::test]
async fn a_picked_question_answer_posts_a_form_reply_the_schema_accepts() -> Test {
    use plasma_tui_core::{AppState, update};
    let mut state = AppState::default();
    update(
        &mut state,
        Msg::SelectSession {
            session_id: "ses_1".to_string(),
        },
    );
    // The fields the question tool sends: a choice and a multi.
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
    update(
        &mut state,
        Msg::FormsLoaded {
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

    let (url, handle) = serve(vec![Value::Null])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(&client, None, effect).await;
    assert!(matches!(msg, Msg::ActionCompleted), "{msg:?}");
    let requests = recorded(handle)?;
    assert_eq!(
        requests[0].line,
        "POST /api/session/ses_1/form/frm_q/reply HTTP/1.1"
    );
    assert_eq!(
        requests[0].body,
        json!({ "answer": { "q0": "Large", "q1": ["tui"] } })
    );
    let document = openapi()?;
    let schema = document
        .pointer("/paths/~1api~1session~1{sessionID}~1form~1{formID}~1reply/post/requestBody/content/application~1json/schema")
        .ok_or("the form reply has no request schema")?;
    conforms(&document, schema, &requests[0].body)?;
    assert!(
        conforms(
            &document,
            schema,
            &json!({ "answer": { "q0": 1, "q1": [2] } })
        )
        .is_err(),
        "the check rejects a wrong value"
    );
    Ok(())
}

#[tokio::test]
async fn background_posts_to_the_session_route_without_waiting_in_order() -> Test {
    let effect = Effect::Background {
        session_id: "ses_1".to_string(),
    };
    assert!(!plasma_tui::wiring::is_ordered(&effect));
    let (url, handle) = serve(vec![Value::Null])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(&client, None, effect).await;
    assert!(matches!(msg, Msg::ActionCompleted), "{msg:?}");
    assert_eq!(
        recorded(handle)?[0].line,
        "POST /api/session/ses_1/background HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn goal_and_rename_patch_the_session_then_reread_it() -> Test {
    let (url, handle) = serve(vec![Value::Null])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::UpdateSession {
            session_id: "ses_1".to_string(),
            title: None,
            metadata: Some(json!({ "goal": { "text": "ship", "status": "active" } })),
        },
    )
    .await;
    assert!(
        matches!(&msg, Msg::SessionPatched { session_id } if session_id == "ses_1"),
        "{msg:?}"
    );
    let requests = recorded(handle)?;
    assert_eq!(requests[0].line, "PATCH /api/session/ses_1 HTTP/1.1");
    assert_eq!(
        requests[0].body,
        json!({ "metadata": { "goal": { "text": "ship", "status": "active" } } }),
        "an unchanged title is not sent"
    );
    Ok(())
}

#[tokio::test]
async fn btw_answers_from_generate() -> Test {
    let (url, handle) = serve(vec![json!({
        "data": { "text": "cargo test", "agent": "build", "model": { "id": "m", "providerID": "p" } }
    })])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::Generate {
            session_id: "ses_1".to_string(),
            question: "how do I test?".to_string(),
        },
    )
    .await;
    let Msg::BtwAnswered { question, answer } = msg else {
        return Err(format!("expected an answer, got {msg:?}").into());
    };
    assert_eq!(question, "how do I test?");
    assert_eq!(answer, Ok("cargo test".to_string()));
    let requests = recorded(handle)?;
    assert_eq!(
        requests[0].line,
        "POST /api/session/ses_1/generate HTTP/1.1"
    );
    assert_eq!(requests[0].body, json!({ "prompt": "how do I test?" }));
    Ok(())
}

#[tokio::test]
async fn undo_interrupts_waits_and_stages_a_revert() -> Test {
    let (url, handle) = serve(vec![
        json!({ "interrupted": true }),
        Value::Null,
        json!({ "data": { "messageID": "msg_3" } }),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::Undo {
            session_id: "ses_1".to_string(),
            message_id: "msg_3".to_string(),
            text: "second".to_string(),
            queued: false,
            running: true,
        },
    )
    .await;
    assert!(
        matches!(&msg, Msg::Undone { text, .. } if text == "second"),
        "{msg:?}"
    );
    let lines: Vec<String> = recorded(handle)?
        .into_iter()
        .map(|request| request.line)
        .collect();
    assert_eq!(
        lines,
        vec![
            "POST /api/session/ses_1/interrupt HTTP/1.1",
            "POST /api/experimental/session/ses_1/wait HTTP/1.1",
            "POST /api/session/ses_1/revert/stage HTTP/1.1",
        ]
    );
    Ok(())
}

#[tokio::test]
async fn undo_cancels_a_prompt_that_is_still_queued() -> Test {
    let (url, handle) = serve(vec![Value::Null])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::Undo {
            session_id: "ses_1".to_string(),
            message_id: "msg_9".to_string(),
            text: "later".to_string(),
            queued: true,
            running: true,
        },
    )
    .await;
    assert!(matches!(msg, Msg::Undone { .. }), "{msg:?}");
    assert_eq!(
        recorded(handle)?[0].line,
        "DELETE /api/session/ses_1/inbox/msg_9 HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn export_writes_the_transcript_to_the_temporary_directory() -> Test {
    let (url, handle) = serve(vec![json!({
        "data": {
            "info": { "id": "ses_export", "title": "Release prep" },
            "messages": [
                { "id": "msg_1", "type": "user", "time": { "created": 1.0 }, "text": "ship it" },
                {
                    "id": "msg_2",
                    "type": "assistant",
                    "time": { "created": 2.0 },
                    "agent": "build",
                    "model": { "id": "m", "providerID": "p" },
                    "content": [{ "type": "text", "text": "shipped" }]
                }
            ]
        }
    })])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::ExportSession {
            session_id: "ses_export".to_string(),
            format: plasma_tui_core::ExportFormat::Markdown,
        },
    )
    .await;
    let Msg::Notice { text, error: false } = msg else {
        return Err(format!("expected a notice, got {msg:?}").into());
    };
    let path = text
        .strip_prefix("exported to ")
        .ok_or("the notice names the file")?;
    let written = std::fs::read_to_string(path)?;
    std::fs::remove_file(path)?;
    assert!(written.starts_with("# Release prep\n"), "{written}");
    assert!(written.contains("## User\n\nship it"), "{written}");
    assert!(
        written.contains("## Assistant (build)\n\nshipped"),
        "{written}"
    );
    assert_eq!(
        recorded(handle)?[0].line,
        "GET /api/experimental/session/ses_export/export HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn a_new_session_starts_with_the_carried_agent_and_model() -> Test {
    let (url, handle) = serve(vec![session("/work/app")])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    execute(
        &client,
        None,
        Effect::CreateSession {
            text: "hello".to_string(),
            agent: Some("plan".to_string()),
            model: Some(plasma_protocol::ModelRef {
                id: "m".to_string(),
                provider_id: "p".to_string(),
                variant: None,
            }),
        },
    )
    .await;
    let body = &recorded(handle)?[0].body;
    assert_eq!(body["agent"], "plan");
    assert_eq!(body["model"], json!({ "id": "m", "providerID": "p" }));
    Ok(())
}

#[test]
fn local_and_read_effects_never_wait_in_the_ordered_queue() {
    use plasma_tui::wiring::is_ordered;
    for effect in [
        Effect::Quit,
        Effect::ClearScreen,
        Effect::FetchSkills,
        Effect::FetchMcp,
        Effect::FetchIntegrations,
        Effect::Generate {
            session_id: "ses_1".to_string(),
            question: "q".to_string(),
        },
    ] {
        assert!(!is_ordered(&effect), "{effect:?}");
    }
    assert!(is_ordered(&Effect::UpdateSession {
        session_id: "ses_1".to_string(),
        title: None,
        metadata: None,
    }));
}

#[tokio::test]
async fn an_oauth_connect_starts_then_polls_until_complete() -> Test {
    let location = json!({ "directory": "/work", "project": { "id": "p" } });
    let (url, handle) = serve(vec![
        json!({
            "location": location,
            "data": {
                "attemptID": "att_1",
                "url": "https://example.test/login",
                "instructions": "sign in",
                "mode": "auto",
                "time": { "created": 1.0, "expires": 2.0 }
            }
        }),
        json!({ "location": location, "data": { "status": "pending", "time": { "created": 1.0, "expires": 2.0 } } }),
        json!({ "location": location, "data": { "status": "complete", "time": { "created": 1.0, "expires": 2.0 } } }),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let started = execute(
        &client,
        None,
        Effect::ConnectOAuth {
            integration: "copilot".to_string(),
            method: "device".to_string(),
        },
    )
    .await;
    let Msg::OAuthStarted { attempt, .. } = started else {
        return Err(format!("expected a started attempt, got {started:?}").into());
    };
    assert_eq!(attempt.url, "https://example.test/login");
    let done = execute(
        &client,
        None,
        Effect::AwaitOAuth {
            integration: "copilot".to_string(),
            attempt: attempt.attempt_id,
        },
    )
    .await;
    assert!(
        matches!(&done, Msg::IntegrationConnected { integration } if integration == "copilot"),
        "{done:?}"
    );
    let recorded = handle.join().map_err(|_| "server thread panicked")?;
    assert_eq!(
        recorded[0].line,
        "POST /api/integration/copilot/connect/oauth HTTP/1.1"
    );
    assert_eq!(recorded[0].body, json!({ "methodID": "device" }));
    assert_eq!(
        recorded[2].line,
        "GET /api/integration/copilot/connect/oauth/att_1 HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn context_and_diff_read_the_session_and_report_a_notice() -> Test {
    let (url, handle) = serve(vec![
        json!({ "data": {
            "model": { "id": "m", "providerID": "p" },
            "limit": { "context": 200000 },
            "measured": 1000,
            "total": 50000,
            "estimated": false,
            "categories": [
                { "category": "tool_results", "tokens": 30000 },
                { "category": "system", "tokens": 20000 }
            ],
            "items": [],
            "omitted": 0
        } }),
        json!({ "data": [
            { "file": "src/lib.rs", "patch": "", "additions": 3, "deletions": 1, "status": "modified" }
        ] }),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let context = execute(
        &client,
        None,
        Effect::FetchContext {
            session_id: "ses_1".to_string(),
        },
    )
    .await;
    let Msg::Notice { text, error: false } = context else {
        return Err(format!("expected a notice, got {context:?}").into());
    };
    assert_eq!(
        text,
        "context 50.0k of 200.0k (25%)\n  tool results 30.0k\n  system 20.0k"
    );
    let diff = execute(
        &client,
        None,
        Effect::FetchDiff {
            session_id: "ses_1".to_string(),
        },
    )
    .await;
    let Msg::Notice { text, error: false } = diff else {
        return Err(format!("expected a notice, got {diff:?}").into());
    };
    assert_eq!(text, "1 file changed, +3 -1\n  M src/lib.rs +3 -1");
    let recorded = handle.join().map_err(|_| "server thread panicked")?;
    assert_eq!(
        recorded[0].line,
        "GET /api/session/ses_1/context/breakdown HTTP/1.1"
    );
    assert_eq!(recorded[1].line, "GET /api/session/ses_1/diff HTTP/1.1");
    Ok(())
}

#[tokio::test]
async fn cd_and_save_agent_reach_the_move_location_and_agent_routes() -> Test {
    let (url, handle) = serve(vec![
        Value::Null,
        json!({
            "directory": "/work/other",
            "project": { "id": "prj_1", "directory": "/work", "canonical": "/work" }
        }),
        json!({
            "location": { "directory": "/work/proj" },
            "data": {
                "id": "reviewer",
                "name": "reviewer",
                "mode": "primary",
                "hidden": false,
                "permissions": []
            }
        }),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let location = LocationQuery::directory("/work/proj".to_string());
    let moved = execute(
        &client,
        Some(&location),
        Effect::MoveSession {
            session_id: "ses_1".to_string(),
            directory: "../other".to_string(),
        },
    )
    .await;
    assert!(
        matches!(&moved, Msg::SessionPatched { session_id } if session_id == "ses_1"),
        "{moved:?}"
    );
    let switched = execute(
        &client,
        Some(&location),
        Effect::ChangeLocation {
            directory: "/work/other".to_string(),
        },
    )
    .await;
    assert!(
        matches!(&switched, Msg::LocationLoaded(info) if info.directory == "/work/other"),
        "{switched:?}"
    );
    let saved = execute(
        &client,
        Some(&location),
        Effect::SaveAgent {
            session_id: "ses_1".to_string(),
            id: "reviewer".to_string(),
            global: true,
        },
    )
    .await;
    assert!(
        matches!(&saved, Msg::AgentSaved { id } if id == "reviewer"),
        "{saved:?}"
    );
    let requests = recorded(handle)?;
    assert_eq!(requests[0].line, "POST /api/session/ses_1/move HTTP/1.1");
    assert_eq!(requests[0].body, json!({ "directory": "../other" }));
    assert!(
        requests[1].line.starts_with("GET /api/location?")
            && requests[1].line.contains("%2Fwork%2Fother"),
        "the new directory, not the current one: {}",
        requests[1].line
    );
    assert!(
        requests[2].line.starts_with("POST /api/agent?"),
        "{}",
        requests[2].line
    );
    assert_eq!(
        requests[2].body,
        json!({ "sessionID": "ses_1", "id": "reviewer", "scope": "global" })
    );
    Ok(())
}

#[test]
fn shell_word_leaves_plain_ids_and_quotes_the_rest() {
    assert_eq!(
        plasma_tui::wiring::shell_word("ses_01HZX-a.b:c"),
        "ses_01HZX-a.b:c"
    );
    assert_eq!(
        plasma_tui::wiring::shell_word("3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f"),
        "3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f"
    );
    assert_eq!(plasma_tui::wiring::shell_word("a b"), "'a b'");
    assert_eq!(plasma_tui::wiring::shell_word("it's"), "'it'\\''s'");
    assert_eq!(plasma_tui::wiring::shell_word(""), "''");
}

#[test]
fn the_resume_line_is_cyan_only_when_asked_and_always_the_plain_command_otherwise() {
    let id = "3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f";
    assert_eq!(
        plasma_tui::wiring::resume_line(id, false),
        "plasma -s 3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f"
    );
    assert_eq!(
        plasma_tui::wiring::resume_line(id, true),
        "\x1b[36mplasma -s 3f2b8c1e-5d4a-4b6c-9e7f-0a1b2c3d4e5f\x1b[0m"
    );
}

#[test]
fn cd_expands_a_leading_tilde_and_shell_variables() {
    use plasma_tui::wiring::expand_dir;
    let var = |k: &str| match k {
        "HOME" => Some("/home/u".to_string()),
        "WORK" => Some("/srv/work".to_string()),
        _ => None,
    };
    assert_eq!(expand_dir("~", var).as_deref(), Ok("/home/u"));
    assert_eq!(
        expand_dir("~/repos/plasma", var).as_deref(),
        Ok("/home/u/repos/plasma")
    );
    assert_eq!(
        expand_dir("$HOME/repos", var).as_deref(),
        Ok("/home/u/repos")
    );
    assert_eq!(
        expand_dir("${WORK}/x-$HOME", var).as_deref(),
        Ok("/srv/work/x-/home/u")
    );
    assert_eq!(expand_dir("../a", var).as_deref(), Ok("../a"));
    assert_eq!(
        expand_dir("~bob", var).as_deref(),
        Ok("~bob"),
        "only ~ and ~/ are the home"
    );
    assert_eq!(expand_dir("a$", var).as_deref(), Ok("a$"));
    assert!(expand_dir("$NOPE/x", var).is_err_and(|e| e.contains("$NOPE")));
}
