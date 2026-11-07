use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use plasma_provider::{Auth, Login};
use serde_json::{Value, json};
use tokio::task::AbortHandle;

use crate::{ApiErr, App, Res, bad, events, id, missing};

const METHOD: &str = "chatgpt";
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
            let cred = plasma_provider::credential(&app.opts.creds).ok();
            let data: Vec<Value> = app
                .opts
                .cells
                .iter()
                .filter(|c| c.auth == Auth::ChatGpt)
                .map(|c| {
                    json!({
                        "id": c.name,
                        "name": "ChatGPT subscription",
                        "methods": [{ "type": "oauth", "id": METHOD, "label": "Log in with ChatGPT" }],
                        "connections": cred.iter().map(|c| json!({ "account": c.account() })).collect::<Vec<_>>(),
                    })
                })
                .collect();
            Ok(json!({ "location": { "directory": dir }, "data": data }))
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
        .opts
        .cells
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
            app.opts.creds.clone(),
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
    plasma_provider::complete_login(&http, &app.opts.oauth, &login, code, &app.opts.creds)
        .await
        .map_err(|e| bad(&e.to_string()))?;
    callback.abort();
    *lock(&status) = Status::Complete;
    Ok(Value::Null)
}
