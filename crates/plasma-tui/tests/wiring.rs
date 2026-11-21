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
    serve_responses(bodies.into_iter().map(|body| ("200 OK", body)).collect())
}

fn serve_responses(responses: Vec<(&'static str, Value)>) -> Result<Served, Box<dyn Error>> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    let handle = std::thread::spawn(move || {
        responses
            .into_iter()
            .filter_map(|(status, body)| {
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
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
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
async fn create_session_posts_the_directory_agent_and_model_and_omits_an_unknown_directory() -> Test
{
    let (url, handle) = serve(vec![session("/work/app"), session("/srv"), session("/srv")])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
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
    let requests = recorded(handle)?;
    assert!(requests[0].line.starts_with("POST /api/session "));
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
    let (url, handle) = serve(vec![admitted(&id), admitted(&id)])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let files = vec![plasma_tui_core::AttachedFile {
        path: "src/main.rs".to_string(),
        absolute: "/work/my proj/src/main.rs".to_string(),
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
    let requests = recorded(handle)?;
    for request in &requests {
        assert!(
            request
                .line
                .starts_with("POST /api/session/ses_new/prompt ")
        );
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
            "uri": "file:///work/my%20proj/src/main.rs",
            "name": "src/main.rs",
            "mention": { "start": 5, "end": 17, "text": "@src/main.rs" }
        }])
    );
    Ok(())
}

#[tokio::test]
async fn mismatched_admission_keeps_the_original_submission_uncertain() -> Test {
    let mut wrong_session = admitted("msg_original");
    wrong_session["data"]["sessionID"] = json!("ses_other");
    let (url, handle) = serve(vec![wrong_session, admitted("msg_other")])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    for _ in 0..2 {
        let msg = execute(
            &client,
            None,
            Effect::AdmitPrompt {
                client_id: "local_original".into(),
                prompt_id: "msg_original".into(),
                intent: plasma_protocol::InputIntent::Queue,
                session_id: "ses_new".into(),
                text: "preserve this submission".into(),
                files: Vec::new(),
            },
        )
        .await;
        assert!(
            matches!(&msg, Msg::PromptChecking { client_id } if client_id == "local_original"),
            "{msg:?}"
        );
    }
    recorded(handle)?;
    Ok(())
}

#[tokio::test]
async fn receipt_reads_validate_identity_and_failed_ack_does_not_reject() -> Test {
    let receipt = json!({
        "sessionID": "ses_1", "requestID": "msg_1", "messageID": "msg_1",
        "intent": "steer", "state": "consumed", "revision": 3, "firstStepID": "step_1"
    });
    let mut wrong = receipt.clone();
    wrong["sessionID"] = json!("wrong");
    let (url, handle) = serve(vec![
        json!({"data": receipt}),
        json!({"data": wrong}),
        json!({"data": null}),
        json!({}),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let fetch = || Effect::FetchInput {
        token: 42,
        session_id: "ses_1".into(),
        input_id: "msg_1".into(),
    };
    assert!(
        matches!(execute(&client, None, fetch()).await, Msg::InputReceiptFetched { token: 42, receipt } if receipt.first_step_id.as_deref() == Some("step_1"))
    );
    assert!(matches!(
        execute(&client, None, fetch()).await,
        Msg::InputReceiptFailed {
            error: plasma_protocol::Error::Malformed(_),
            ..
        }
    ));
    assert!(matches!(
        execute(&client, None, fetch()).await,
        Msg::InputReceiptAbsent { token: 42, session_id, input_id }
            if session_id == "ses_1" && input_id == "msg_1"
    ));
    assert!(matches!(
        execute(
            &client,
            None,
            Effect::AdmitPrompt {
                client_id: "local_1".into(),
                prompt_id: "msg_1".into(),
                intent: plasma_protocol::InputIntent::Steer,
                session_id: "ses_1".into(),
                text: "not safe to retry".into(),
                files: Vec::new(),
            }
        )
        .await,
        Msg::PromptChecking { .. }
    ));
    let requests = recorded(handle)?;
    assert!(
        requests[0]
            .line
            .starts_with("GET /api/session/ses_1/input/msg_1 ")
    );
    assert!(
        requests[3]
            .line
            .starts_with("POST /api/session/ses_1/prompt ")
    );
    Ok(())
}

#[tokio::test]
async fn unknown_session_receipt_lookup_is_an_http_failure() -> Test {
    let (url, handle) = serve_responses(vec![(
        "404 Not Found",
        json!({"message": "unknown session"}),
    )])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::FetchInput {
            token: 43,
            session_id: "ses_missing".into(),
            input_id: "msg_1".into(),
        },
    )
    .await;
    assert!(matches!(
        msg,
        Msg::InputReceiptFailed {
            token: 43,
            session_id,
            input_id,
            error: plasma_protocol::Error::NotFound(_),
        } if session_id == "ses_missing" && input_id == "msg_1"
    ));
    let requests = recorded(handle)?;
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]
            .line
            .starts_with("GET /api/session/ses_missing/input/msg_1 ")
    );
    Ok(())
}

#[tokio::test]
async fn a_failed_reply_names_the_session_that_asked() -> Test {
    for effect in [
        Effect::ReplyPermission {
            session_id: "ses_child".into(),
            request_id: "per_1".into(),
            decision: plasma_protocol::PermissionReply::Once,
        },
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
        let (url, handle) =
            serve_responses(vec![("400 Bad Request", json!({"message": "rejected"}))])?;
        let client = Client::new(Endpoint::parse(&url)?)?;
        let msg = execute(&client, None, effect).await;
        assert!(
            matches!(&msg, Msg::ActionFailed { session_id: Some(id), .. } if id == "ses_child"),
            "{msg:?}"
        );
        recorded(handle)?;
    }
    Ok(())
}

#[test]
fn mutations_are_ordered_and_reads_interrupts_and_local_effects_are_not() {
    use plasma_tui::wiring::is_ordered;
    let ses = || "ses_1".to_string();
    for effect in [
        Effect::CreateSession {
            text: "first".to_string(),
            agent: None,
            model: None,
        },
        Effect::ReplyPermission {
            session_id: ses(),
            request_id: "per_1".to_string(),
            decision: plasma_protocol::PermissionReply::Once,
        },
        Effect::UpdateSession {
            session_id: ses(),
            title: None,
            metadata: None,
        },
    ] {
        assert!(is_ordered(&effect), "{effect:?}");
    }
    for effect in [
        Effect::FetchActive { generation: 1 },
        Effect::Interrupt { session_id: ses() },
        Effect::Background { session_id: ses() },
        Effect::RunShell {
            session_id: ses(),
            command: "cargo test".to_string(),
            background: false,
        },
        Effect::SetScreen { mode: None },
        Effect::Quit,
        Effect::FetchSkills,
        Effect::Generate {
            session_id: ses(),
            question: "q".to_string(),
        },
    ] {
        assert!(!is_ordered(&effect), "{effect:?}");
    }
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

#[tokio::test]
async fn the_workflow_script_is_read_through_the_server_and_its_digest_starts_the_run() -> Test {
    let script = "export default async () => \"ok\"\n";
    let digest = plasma_tui_core::script_digest(script);
    let (url, handle) = serve(vec![
        json!({ "script": script, "digest": digest }),
        json!({ "id": "wfr_1", "sessionID": "ses_1", "workflow": "review", "source": "project", "status": "running", "time": { "created": 1.0, "updated": 1.0 } }),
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
            input: Some("review the parser".into()),
        },
    )
    .await;
    let Msg::WorkflowScriptLoaded {
        script: read,
        input,
        ..
    } = loaded
    else {
        return Err(format!("expected the script, got {loaded:?}").into());
    };
    assert_eq!(read, script);
    let started = execute(
        &client,
        Some(&location),
        Effect::StartWorkflow {
            session_id: "ses_1".to_string(),
            workflow: "review".to_string(),
            input,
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
    assert_eq!(requests[1].body["input"], "review the parser");
    assert!(requests[1].body.get("args").is_none());
    assert!(requests[1].body.get("script").is_none());
    Ok(())
}

#[test]
fn the_reload_states_match_what_the_cli_schema_decodes() -> Test {
    use plasma_tui::wiring::{ReloadIntent, ReloadState};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/reload-states.json");
    let states: Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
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
async fn session_effects_reach_their_routes_and_answer() -> Test {
    let (url, handle) = serve(vec![
        Value::Null,
        Value::Null,
        json!({ "data": { "text": "cargo test", "agent": "build", "model": { "id": "m", "providerID": "p" } } }),
        json!({ "interrupted": true }),
        Value::Null,
        json!({ "data": { "messageID": "msg_3" } }),
        Value::Null,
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
        json!({ "data": {
            "info": { "id": "ses_1", "title": "Release prep" },
            "messages": [
                { "id": "msg_1", "type": "user", "time": { "created": 1.0 }, "text": "ship it" },
                { "id": "msg_2", "type": "assistant", "time": { "created": 2.0 }, "agent": "build",
                  "model": { "id": "m", "providerID": "p" }, "content": [{ "type": "text", "text": "shipped" }] }
            ]
        } }),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let ses = || "ses_1".to_string();
    let undo = |message_id: &str, queued: bool| Effect::Undo {
        session_id: ses(),
        message_id: message_id.to_string(),
        text: "second".to_string(),
        queued,
        running: true,
    };
    let mut msgs = Vec::new();
    for effect in [
        Effect::Background { session_id: ses() },
        Effect::UpdateSession {
            session_id: ses(),
            title: None,
            metadata: Some(json!({ "goal": { "text": "ship", "status": "active" } })),
        },
        Effect::Generate {
            session_id: ses(),
            question: "how do I test?".to_string(),
        },
        undo("msg_3", false),
        undo("msg_9", true),
        Effect::FetchContext { session_id: ses() },
        Effect::FetchDiff { session_id: ses() },
        Effect::ExportSession {
            session_id: ses(),
            format: plasma_tui_core::ExportFormat::Markdown,
        },
    ] {
        msgs.push(execute(&client, None, effect).await);
    }
    assert!(matches!(msgs[0], Msg::ActionCompleted), "{:?}", msgs[0]);
    assert!(matches!(&msgs[1], Msg::SessionPatched { session_id } if session_id == "ses_1"));
    assert!(
        matches!(&msgs[2], Msg::BtwAnswered { answer: Ok(text), .. } if text == "cargo test"),
        "{:?}",
        msgs[2]
    );
    assert!(matches!(&msgs[3], Msg::Undone { text, .. } if text == "second"));
    assert!(matches!(&msgs[4], Msg::Undone { .. }));
    let notices: Vec<&str> = msgs[5..]
        .iter()
        .filter_map(|msg| match msg {
            Msg::Notice { text, error: false } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        notices[..2],
        [
            "context 50.0k 50.0k/200.0k (25%) ███░░░░░░░\n  tool results 30.0k\n  system 20.0k",
            "1 file changed, +3 -1\n  M src/lib.rs +3 -1"
        ]
    );
    let path = notices[2]
        .strip_prefix("exported to ")
        .ok_or("the notice names the file")?;
    let written = std::fs::read_to_string(path)?;
    std::fs::remove_file(path)?;
    assert!(written.starts_with("# Release prep\n"), "{written}");
    assert!(
        written.contains("## Assistant (build)\n\nshipped"),
        "{written}"
    );
    let requests = recorded(handle)?;
    let lines: Vec<&str> = requests.iter().map(|r| r.line.as_str()).collect();
    assert_eq!(
        lines,
        [
            "POST /api/session/ses_1/background HTTP/1.1",
            "PATCH /api/session/ses_1 HTTP/1.1",
            "POST /api/session/ses_1/generate HTTP/1.1",
            "POST /api/session/ses_1/interrupt HTTP/1.1",
            "POST /api/experimental/session/ses_1/wait HTTP/1.1",
            "POST /api/session/ses_1/revert/stage HTTP/1.1",
            "DELETE /api/session/ses_1/inbox/msg_9 HTTP/1.1",
            "GET /api/session/ses_1/context/breakdown HTTP/1.1",
            "GET /api/session/ses_1/diff HTTP/1.1",
            "GET /api/experimental/session/ses_1/export HTTP/1.1",
        ]
    );
    assert_eq!(
        requests[1].body,
        json!({ "metadata": { "goal": { "text": "ship", "status": "active" } } }),
        "an unchanged title is not sent"
    );
    assert_eq!(requests[2].body, json!({ "prompt": "how do I test?" }));
    Ok(())
}

#[tokio::test]
async fn an_oauth_attempt_polls_until_complete() -> Test {
    let poll = |status: &str| {
        json!({
            "location": { "directory": "/work", "project": { "id": "p" } },
            "data": { "status": status, "time": { "created": 1.0, "expires": 2.0 } }
        })
    };
    let (url, handle) = serve(vec![poll("pending"), poll("complete")])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let done = execute(
        &client,
        None,
        Effect::AwaitOAuth {
            integration: "copilot".to_string(),
            attempt: "att_1".to_string(),
        },
    )
    .await;
    assert!(
        matches!(&done, Msg::IntegrationConnected { integration } if integration == "copilot"),
        "{done:?}"
    );
    assert_eq!(
        recorded(handle)?[1].line,
        "GET /api/integration/copilot/connect/oauth/att_1 HTTP/1.1"
    );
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
            "data": { "id": "reviewer", "name": "reviewer", "mode": "primary", "hidden": false, "permissions": [] }
        }),
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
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
        Effect::SaveAgent {
            session_id: "ses_1".to_string(),
            id: "reviewer".to_string(),
            global: true,
        },
    ] {
        msgs.push(execute(&client, Some(&location), effect).await);
    }
    assert!(matches!(&msgs[0], Msg::SessionPatched { .. }), "{msgs:?}");
    assert!(
        matches!(&msgs[1], Msg::LocationLoaded(info) if info.directory == "/work/other"),
        "{msgs:?}"
    );
    assert!(
        matches!(&msgs[2], Msg::AgentSaved { id } if id == "reviewer"),
        "{msgs:?}"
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
    assert!(requests[2].line.starts_with("POST /api/agent?"));
    assert_eq!(
        requests[2].body,
        json!({ "sessionID": "ses_1", "id": "reviewer", "scope": "global" })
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

#[tokio::test]
async fn inspect_context_returns_typed_items_instead_of_a_notice() -> Test {
    let data = json!({
        "limit": { "context": 10_000 },
        "total": 2_000,
        "estimated": true,
        "categories": [{
            "category": "instructions", "tokens": 2_000,
            "items": [{ "label": "AGENTS.md", "tokens": 2_000 }]
        }]
    });
    let (url, handle) = serve(vec![json!({ "data": data })])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::FetchInspectContext {
            session_id: "ses_1".into(),
        },
    )
    .await;
    match msg {
        Msg::InspectContextLoaded {
            session_id,
            result: Ok(context),
        } => {
            assert_eq!(session_id, "ses_1");
            assert_eq!(
                context,
                serde_json::from_value::<plasma_protocol::ContextBreakdown>(data)?
            );
            assert_eq!(context.categories[0].items[0].label, "AGENTS.md");
            assert_eq!(context.categories[0].items[0].tokens, 2_000);
        }
        msg => return Err(format!("expected typed inspect context, got {msg:?}").into()),
    }
    let requests = recorded(handle)?;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].line,
        "GET /api/session/ses_1/context/breakdown HTTP/1.1"
    );
    Ok(())
}

#[tokio::test]
async fn inspect_context_decode_failure_is_scoped_to_the_session() -> Test {
    let (url, handle) = serve(vec![json!({ "data": { "total": "invalid" } })])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    let msg = execute(
        &client,
        None,
        Effect::FetchInspectContext {
            session_id: "ses_1".into(),
        },
    )
    .await;
    assert!(
        matches!(&msg, Msg::InspectContextLoaded { session_id, result: Err(error) }
        if session_id == "ses_1" && !error.is_empty()),
        "{msg:?}"
    );
    assert_eq!(recorded(handle)?.len(), 1);
    Ok(())
}

enum Want {
    Reread,
    Quiet,
    Failed,
    Queue { forms: bool, retryable: bool },
}

async fn settles(client: &Client, reads: Vec<(Effect, Want)>) -> Test {
    for (effect, want) in reads {
        let name = format!("{effect:?}");
        let msg = execute(client, None, effect).await;
        let settled = match (&msg, &want) {
            (Msg::ReadRetry, Want::Reread)
            | (Msg::ActionCompleted, Want::Quiet)
            | (Msg::ActionFailed { .. }, Want::Failed) => true,
            (
                Msg::QueueReadFailed {
                    session_id,
                    generation: 0,
                    forms,
                    retryable,
                },
                Want::Queue {
                    forms: want_forms,
                    retryable: want_retryable,
                },
            ) => session_id == "ses_1" && forms == want_forms && retryable == want_retryable,
            _ => false,
        };
        assert!(settled, "{name} produced {msg:?}");
    }
    Ok(())
}

fn rereads(retryable: bool) -> Vec<(Effect, Want)> {
    let sid = || "ses_1".to_string();
    let read = || {
        if retryable {
            Want::Reread
        } else {
            Want::Failed
        }
    };
    let queue = |forms| Want::Queue { forms, retryable };
    vec![
        (Effect::FetchSession { session_id: sid() }, read()),
        (
            Effect::FetchMessages {
                session_id: sid(),
                limit: 10,
                cursor: None,
                generation: 0,
            },
            read(),
        ),
        (
            Effect::FetchPermissions {
                generation: 0,
                session_id: sid(),
            },
            queue(false),
        ),
        (
            Effect::FetchForms {
                session_id: sid(),
                generation: 0,
            },
            queue(true),
        ),
        (Effect::FetchTasks { session_id: sid() }, read()),
        (
            Effect::FetchActive { generation: 0 },
            if retryable { Want::Reread } else { Want::Quiet },
        ),
    ]
}

#[tokio::test]
async fn transport_failures_of_background_reads_ask_for_a_reread() -> Test {
    let url = {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        format!("http://{}", listener.local_addr()?)
    };
    let client = Client::new(Endpoint::parse(&url)?)?;
    let mut reads = rereads(true);
    reads.extend([
        (
            Effect::FetchWorkflow {
                run_id: "run_1".to_string(),
            },
            Want::Quiet,
        ),
        (Effect::FetchLocation, Want::Quiet),
        (Effect::FetchConfig, Want::Quiet),
        (Effect::FetchSkillSettings, Want::Quiet),
    ]);
    settles(&client, reads).await
}

#[tokio::test]
async fn server_errors_of_background_reads_ask_for_a_reread() -> Test {
    let (url, handle) = serve_responses(vec![
        (
            "503 Service Unavailable",
            json!({ "message": "restarting" })
        );
        6
    ])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    settles(&client, rereads(true)).await?;
    assert_eq!(recorded(handle)?.len(), 6);
    Ok(())
}

#[tokio::test]
async fn rejected_background_reads_are_not_reread() -> Test {
    let (url, handle) = serve_responses(vec![("400 Bad Request", json!({ "message": "no" })); 6])?;
    let client = Client::new(Endpoint::parse(&url)?)?;
    settles(&client, rereads(false)).await?;
    assert_eq!(recorded(handle)?.len(), 6);
    Ok(())
}
