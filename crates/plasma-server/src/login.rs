use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use plasma_provider::{Auth, Login};
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use crate::{ApiErr, App, Res, bad, events, id, missing};

const METHOD: &str = "chatgpt";
const CUSTOM: &str = "custom";
const TTL: Duration = Duration::from_secs(600);

pub struct Attempt {
    id: String,
    integration: String,
    login: Login,
    status: Arc<Mutex<Status>>,
    callback: AbortHandle,
}

enum Status {
    Pending,
    Complete,
    Failed(String),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub async fn handle(app: &App, op: &str, p: &[String], dir: &str, body: &Value) -> Res {
    let integration = p.first().map_or("", String::as_str);
    let attempt = p.get(1).map_or("", String::as_str);
    match op {
        "integration.list" => {
            let http = plasma_provider::http_client().map_err(|e| ApiErr(500, e.to_string()))?;
            let mut data = Vec::new();
            for c in app.k.cells() {
                let method = match c.auth {
                    Auth::None => continue,
                    Auth::ChatGpt => {
                        json!({ "type": "oauth", "id": METHOD, "label": "Log in with ChatGPT" })
                    }
                    Auth::Key { .. } => json!({ "type": "key", "label": "API key" }),
                };
                let connected = match c.auth {
                    Auth::ChatGpt => plasma_provider::credential(app.k.cred_dir()).is_ok(),
                    _ => plasma_provider::key(&http, &c, app.k.cred_dir())
                        .await
                        .is_ok_and(|k| k.is_some()),
                };
                data.push(json!({
                    "id": c.name,
                    "name": c.base_url,
                    "methods": [method],
                    "connections": if connected { vec![json!({})] } else { Vec::new() },
                }));
            }
            data.push(json!({
                "id": CUSTOM,
                "name": "any OpenAI-compatible API: /login custom <name> <base-url> [key]",
                "methods": [{ "type": "custom", "label": "base URL and key" }],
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
            if !app
                .k
                .cells()
                .iter()
                .any(|c| c.name == integration && matches!(c.auth, Auth::Key { .. }))
            {
                return Err(missing(&format!("{integration} takes no API key")));
            }
            plasma_provider::save_key(app.k.cred_dir(), integration, key)
                .map_err(|e| ApiErr(500, e.to_string()))?;
            app.listed.lock().await.remove(integration);
            Ok(Value::Null)
        }
        "integration.custom.connect" => {
            if integration == CUSTOM {
                return Err(bad(
                    "name the provider: /login custom <name> <base-url> [key]",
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
            let cell =
                plasma_provider::install(&app.opts.cells, integration, base_url, key.is_some())
                    .map_err(|e| bad(&e.to_string()))?;
            if let Some(key) = key {
                plasma_provider::save_key(app.k.cred_dir(), integration, key)
                    .map_err(|e| ApiErr(500, e.to_string()))?;
            }
            app.k.put_cell(cell);
            app.listed.lock().await.remove(integration);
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
    if !app
        .k
        .cells()
        .iter()
        .any(|c| c.name == integration && c.auth == Auth::ChatGpt)
    {
        return Err(missing(&format!("{integration} has no login")));
    }
    if body.get("methodID").and_then(Value::as_str) != Some(METHOD) {
        return Err(bad(&format!("{integration} logs in with method {METHOD}")));
    }
    let login =
        plasma_provider::login_url(&app.opts.oauth).map_err(|e| ApiErr(500, e.to_string()))?;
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
    let created = events::now();
    let attempt_id = id("login");
    let url = login.url.clone();
    // A new attempt frees the loopback port the previous one listens on.
    if let Some(prev) = lock(&app.login).replace(Attempt {
        id: attempt_id.clone(),
        integration: integration.to_owned(),
        login,
        status,
        callback: task.abort_handle(),
    }) {
        prev.callback.abort();
    }
    Ok(json!({ "data": {
        "attemptID": attempt_id,
        "url": url,
        "instructions": "",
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
    let (login, status, callback) = {
        let cur = lock(&app.login);
        let a = cur
            .as_ref()
            .filter(|a| a.id == attempt && a.integration == integration)
            .ok_or_else(|| missing(&format!("unknown login attempt {attempt}")))?;
        if !matches!(*lock(&a.status), Status::Pending) {
            return Err(ApiErr(409, "the login attempt has ended".into()));
        }
        (a.login.clone(), Arc::clone(&a.status), a.callback.clone())
    };
    let http = plasma_provider::http_client().map_err(|e| ApiErr(500, e.to_string()))?;
    plasma_provider::complete_login(&http, &app.opts.oauth, &login, code, app.k.cred_dir())
        .await
        .map_err(|e| bad(&e.to_string()))?;
    callback.abort();
    *lock(&status) = Status::Complete;
    Ok(Value::Null)
}
