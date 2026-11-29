use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use plasma_provider::{Auth, Login, Wire};
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use super::{ApiErr, App, Res, bad, events, id, missing};

const CHATGPT_METHOD: &str = "chatgpt";
const ANTHROPIC_METHOD: &str = "anthropic";
const CUSTOM: &str = "custom";
const TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Flow {
    ChatGpt,
    Anthropic,
}

pub struct Attempt {
    id: String,
    integration: String,
    flow: Flow,
    login: Login,
    status: Arc<Mutex<Status>>,
    callback: AbortHandle,
}

impl Drop for Attempt {
    fn drop(&mut self) {
        self.callback.abort();
    }
}

enum Status {
    Pending,
    Complete,
    Failed(String),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub async fn handle(app: &App, op: &str, p: &[&str], dir: &str, body: &Value) -> Res {
    let integration = p.first().copied().unwrap_or("");
    let attempt = p.get(1).copied().unwrap_or("");
    match op {
        "integration.list" => {
            let mut data = Vec::new();
            for c in app.k.providers() {
                let methods = match c.auth {
                    Auth::None => continue,
                    Auth::ChatGpt => vec![json!({
                        "type": "oauth",
                        "id": CHATGPT_METHOD,
                        "label": "ChatGPT Plus/Pro subscription (OAuth)"
                    })],
                    Auth::Anthropic => vec![
                        json!({
                            "type": "oauth",
                            "id": ANTHROPIC_METHOD,
                            "label": "Claude Pro/Max subscription (OAuth)"
                        }),
                        json!({
                            "type": "key",
                            "label": "API key or setup token"
                        }),
                    ],
                    Auth::Key { .. } => vec![json!({ "type": "key", "label": "API key" })],
                };
                let connected = c.has_credentials(app.k.cred_dir());
                data.push(json!({
                    "id": c.name,
                    "name": c.base_url,
                    "methods": methods,
                    "connections": if connected { vec![json!({})] } else { Vec::new() },
                }));
            }
            data.push(json!({
                "id": CUSTOM,
                "name": "any OpenAI or Anthropic-compatible API: /connect custom <name> <base-url> [key]",
                "methods": [{ "type": "custom", "label": "base URL, wire and optional key" }],
                "connections": [],
            }));
            Ok(json!({ "location": { "directory": dir }, "data": data }))
        }
        "integration.connect.key" => {
            let key = body
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|k| !k.is_empty())
                .ok_or_else(|| bad("key is required"))?;
            if !app.k.providers().iter().any(|c| {
                c.name == integration && matches!(c.auth, Auth::Key { .. } | Auth::Anthropic)
            }) {
                return Err(missing(&format!("{integration} takes no API key")));
            }
            plasma_provider::save_key(app.k.cred_dir(), integration, key)
                .map_err(|e| ApiErr(500, e.to_string()))?;
            Ok(Value::Null)
        }
        "integration.custom.connect" => {
            if integration == CUSTOM {
                return Err(bad(
                    "name the provider: /connect custom <name> <base-url> [key]",
                ));
            }
            let base_url = body
                .get("baseURL")
                .and_then(Value::as_str)
                .ok_or_else(|| bad("baseURL is required"))?;
            let key = body
                .get("key")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|k| !k.is_empty());
            let wire = match body
                .get("wire")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|w| !w.is_empty())
            {
                None | Some("openai-chat") => Wire::OpenaiChat,
                Some("openai-responses") => Wire::OpenaiResponses,
                Some("anthropic") => Wire::Anthropic,
                Some(other) => {
                    return Err(bad(&format!(
                        "unknown wire `{other}`; use openai-chat, openai-responses, or anthropic"
                    )));
                }
            };
            super::providers::upsert_custom(app, integration, wire, base_url, key)?;
            Ok(Value::Null)
        }
        "integration.oauth.connect" => connect(app, integration, body),
        "integration.oauth.status" => {
            let cur = lock(&app.login);
            let a = cur
                .as_ref()
                .filter(|a| a.id == attempt && a.integration == integration)
                .ok_or_else(|| missing(&format!("unknown login attempt {attempt}")))?;
            let (status, message) = match &*lock(&a.status) {
                Status::Pending => ("pending", None),
                Status::Complete => ("complete", None),
                Status::Failed(m) => ("failed", Some(m.clone())),
            };
            Ok(json!({ "data": { "status": status, "message": message } }))
        }
        "integration.oauth.complete" => complete(app, integration, attempt, body).await,
        o => Err(missing(&format!("{o} is not available in this build"))),
    }
}

fn connect(app: &App, integration: &str, body: &Value) -> Res {
    let provider = app
        .k
        .providers()
        .into_iter()
        .find(|c| c.name == integration)
        .ok_or_else(|| missing(&format!("{integration} has no login")))?;
    let flow = match provider.auth {
        Auth::ChatGpt => {
            if body.get("methodID").and_then(Value::as_str) != Some(CHATGPT_METHOD) {
                return Err(bad(&format!(
                    "{integration} logs in with method {CHATGPT_METHOD}"
                )));
            }
            Flow::ChatGpt
        }
        Auth::Anthropic => {
            if body.get("methodID").and_then(Value::as_str) != Some(ANTHROPIC_METHOD) {
                return Err(bad(&format!(
                    "{integration} logs in with method {ANTHROPIC_METHOD}"
                )));
            }
            Flow::Anthropic
        }
        _ => return Err(missing(&format!("{integration} has no login"))),
    };

    let (login, instructions, status, callback) = match flow {
        Flow::ChatGpt => {
            let login = plasma_provider::login_url(&app.opts.oauth)
                .map_err(|e| ApiErr(500, e.to_string()))?;
            let status = Arc::new(Mutex::new(Status::Pending));
            let task = {
                let (oauth, login, creds, status) = (
                    app.opts.oauth.clone(),
                    login.clone(),
                    app.k.cred_dir().to_owned(),
                    Arc::clone(&status),
                );
                tokio::spawn(async move {
                    let r = tokio::time::timeout(TTL, async {
                        let url = plasma_provider::callback(&oauth, &login).await?;
                        let http = plasma_provider::http_client()?;
                        plasma_provider::complete_login(&http, &oauth, &login, &url, &creds).await
                    })
                    .await;
                    *lock(&status) = match r {
                        Ok(Ok(_)) => Status::Complete,
                        Ok(Err(e)) => Status::Failed(e.to_string()),
                        Err(_) => Status::Failed("the login expired".into()),
                    };
                })
            };
            (login, "", status, task.abort_handle())
        }
        Flow::Anthropic => {
            let login = plasma_provider::anthropic_login_url(&app.anthropic_oauth)
                .map_err(|e| ApiErr(500, e.to_string()))?;
            let status = Arc::new(Mutex::new(Status::Pending));
            let task = {
                let status = Arc::clone(&status);
                tokio::spawn(async move {
                    tokio::time::sleep(TTL).await;
                    let mut guard = lock(&status);
                    if matches!(*guard, Status::Pending) {
                        *guard = Status::Failed("the login expired".into());
                    }
                })
            };
            (
                login,
                "sign in with Claude, then paste the code shown on the callback page",
                status,
                task.abort_handle(),
            )
        }
    };

    let created = events::now();
    let attempt_id = id("login");
    let url = login.url.clone();
    // Replacing drops any previous attempt, whose `Drop` aborts its listener
    // and frees the loopback port.
    let _prev = lock(&app.login).replace(Attempt {
        id: attempt_id.clone(),
        integration: integration.to_owned(),
        flow,
        login,
        status,
        callback,
    });
    Ok(json!({ "data": {
        "attemptID": attempt_id,
        "url": url,
        "instructions": instructions,
        "mode": "code",
        "time": { "created": created, "expires": created + 600_000 },
    }}))
}

async fn complete(app: &App, integration: &str, attempt: &str, body: &Value) -> Res {
    let code = body
        .get("code")
        .and_then(Value::as_str)
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| bad("code is required"))?;
    let (flow, login, status, callback) = {
        let cur = lock(&app.login);
        let a = cur
            .as_ref()
            .filter(|a| a.id == attempt && a.integration == integration)
            .ok_or_else(|| missing(&format!("unknown login attempt {attempt}")))?;
        if !matches!(*lock(&a.status), Status::Pending) {
            return Err(ApiErr(409, "the login attempt has ended".into()));
        }
        (
            a.flow,
            a.login.clone(),
            Arc::clone(&a.status),
            a.callback.clone(),
        )
    };
    let http = plasma_provider::http_client().map_err(|e| ApiErr(500, e.to_string()))?;
    match flow {
        Flow::ChatGpt => {
            plasma_provider::complete_login(&http, &app.opts.oauth, &login, code, app.k.cred_dir())
                .await
                .map_err(|e| bad(&e.to_string()))?;
        }
        Flow::Anthropic => {
            plasma_provider::complete_anthropic_login(
                &http,
                &app.anthropic_oauth,
                &login,
                code,
                app.k.cred_dir(),
            )
            .await
            .map_err(|e| bad(&e.to_string()))?;
        }
    }
    callback.abort();
    *lock(&status) = Status::Complete;
    Ok(Value::Null)
}
