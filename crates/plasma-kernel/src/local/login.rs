use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use plasma_protocol::{
    AttemptStatus, AttemptTime, Error as ProtocolError, IntegrationInfo, IntegrationMethod,
    OAuthAttempt,
};
use plasma_provider::{Auth, GoogleClient, Login, OAuth, Wire};
use serde_json::json;
use tokio::task::AbortHandle;

use super::{App, bad_request, events, id, not_found};

const CHATGPT_METHOD: &str = "chatgpt";
const ANTHROPIC_METHOD: &str = "anthropic";
const GOOGLE_METHOD: &str = "google";
const CUSTOM: &str = "custom";
const TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
enum Flow {
    ChatGpt,
    Anthropic,
    Google(OAuth, GoogleClient),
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
    Exchanging,
    Complete,
    Failed(String),
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn list(app: &App) -> Vec<IntegrationInfo> {
    let mut data = Vec::new();
    for c in app.k.providers() {
        let methods = match c.auth {
            Auth::None => continue,
            Auth::ChatGpt => vec![IntegrationMethod {
                kind: "oauth".into(),
                id: Some(CHATGPT_METHOD.into()),
                label: Some("ChatGPT Plus/Pro subscription (OAuth)".into()),
            }],
            Auth::Anthropic => vec![
                IntegrationMethod {
                    kind: "oauth".into(),
                    id: Some(ANTHROPIC_METHOD.into()),
                    label: Some("Claude Pro/Max subscription (OAuth)".into()),
                },
                IntegrationMethod {
                    kind: "key".into(),
                    id: None,
                    label: Some("API key or setup token".into()),
                },
            ],
            Auth::Key { .. } => vec![IntegrationMethod {
                kind: "key".into(),
                id: None,
                label: Some("API key".into()),
            }],
            Auth::Google { .. } => vec![
                IntegrationMethod {
                    kind: "oauth".into(),
                    id: Some(GOOGLE_METHOD.into()),
                    label: Some("Google account (OAuth)".into()),
                },
                IntegrationMethod {
                    kind: "key".into(),
                    id: None,
                    label: Some("API key".into()),
                },
            ],
        };
        let connected = c.has_credentials(app.k.cred_dir());
        data.push(IntegrationInfo {
            id: c.name,
            name: c.base_url,
            methods,
            connections: if connected {
                vec![json!({})]
            } else {
                Vec::new()
            },
        });
    }
    data.push(IntegrationInfo {
        id: CUSTOM.into(),
        name: "any OpenAI, Anthropic, or Gemini-compatible API: /connect custom <name> <base-url> [key]"
            .into(),
        methods: vec![IntegrationMethod {
            kind: "custom".into(),
            id: None,
            label: Some("base URL, wire and optional key".into()),
        }],
        connections: Vec::new(),
    });
    data
}

pub(super) fn connect_key(app: &App, integration: &str, key: &str) -> Result<(), ProtocolError> {
    let key = key.trim();
    if key.is_empty() {
        return Err(bad_request("key is required"));
    }
    if !app.k.providers().iter().any(|c| {
        c.name == integration
            && matches!(
                c.auth,
                Auth::Key { .. } | Auth::Anthropic | Auth::Google { .. }
            )
    }) {
        return Err(not_found(&format!("{integration} takes no API key")));
    }
    plasma_provider::save_key(app.k.cred_dir(), integration, key)
        .map_err(|e| ProtocolError::Retryable(e.to_string()))
}

pub(super) fn connect_custom(
    app: &App,
    integration: &str,
    base_url: &str,
    key: Option<&str>,
    wire: Option<&str>,
) -> Result<(), ProtocolError> {
    if integration == CUSTOM {
        return Err(bad_request(
            "name the provider: /connect custom <name> <base-url> [key]",
        ));
    }
    let key = key.map(str::trim).filter(|k| !k.is_empty());
    let wire = match wire.map(str::trim).filter(|w| !w.is_empty()) {
        None | Some("openai-chat") => Wire::OpenaiChat,
        Some("openai-responses") => Wire::OpenaiResponses,
        Some("anthropic") => Wire::Anthropic,
        Some("gemini") => Wire::Gemini,
        Some(other) => {
            return Err(bad_request(&format!(
                "unknown wire `{other}`; use openai-chat, openai-responses, anthropic, or gemini"
            )));
        }
    };
    super::providers::upsert_custom(app, integration, wire, base_url, key)?;
    Ok(())
}

pub(super) fn connect_oauth(
    app: &App,
    integration: &str,
    method: &str,
) -> Result<OAuthAttempt, ProtocolError> {
    let provider = app
        .k
        .providers()
        .into_iter()
        .find(|c| c.name == integration)
        .ok_or_else(|| not_found(&format!("{integration} has no login")))?;
    let flow = match provider.auth {
        Auth::ChatGpt => {
            if method != CHATGPT_METHOD {
                return Err(bad_request(&format!(
                    "{integration} logs in with method {CHATGPT_METHOD}"
                )));
            }
            Flow::ChatGpt
        }
        Auth::Anthropic => {
            if method != ANTHROPIC_METHOD {
                return Err(bad_request(&format!(
                    "{integration} logs in with method {ANTHROPIC_METHOD}"
                )));
            }
            Flow::Anthropic
        }
        Auth::Google { .. } => {
            if method != GOOGLE_METHOD {
                return Err(bad_request(&format!(
                    "{integration} logs in with method {GOOGLE_METHOD}"
                )));
            }
            let client = plasma_provider::google_client(&provider)
                .map_err(|e| bad_request(&e.to_string()))?;
            let oauth = OAuth::google().map_err(|e| ProtocolError::Retryable(e.to_string()))?;
            Flow::Google(oauth, client)
        }
        _ => return Err(not_found(&format!("{integration} has no login"))),
    };

    let (login, instructions, status, callback) = match &flow {
        Flow::ChatGpt => {
            let login = plasma_provider::login_url(&app.opts.oauth)
                .map_err(|e| ProtocolError::Retryable(e.to_string()))?;
            let status = Arc::new(Mutex::new(Status::Pending));
            let task = {
                let (http, oauth, login, creds, status) = (
                    app.k.http().clone(),
                    app.opts.oauth.clone(),
                    login.clone(),
                    app.k.cred_dir().to_owned(),
                    Arc::clone(&status),
                );
                tokio::spawn(async move {
                    let r = tokio::time::timeout(TTL, async {
                        let url = plasma_provider::callback(&oauth, &login).await?;
                        {
                            let mut guard = lock(&status);
                            if !matches!(*guard, Status::Pending) {
                                return Ok(None);
                            }
                            *guard = Status::Exchanging;
                        }
                        plasma_provider::complete_login(&http, &oauth, &login, &url, &creds)
                            .await
                            .map(Some)
                    })
                    .await;
                    let mut guard = lock(&status);
                    match r {
                        Ok(Ok(Some(_))) => *guard = Status::Complete,
                        Ok(Ok(None)) => {}
                        Ok(Err(e)) => *guard = Status::Failed(e.to_string()),
                        Err(_) if matches!(*guard, Status::Pending) => {
                            *guard = Status::Failed("the login expired".into());
                        }
                        Err(_) => {}
                    }
                })
            };
            (login, "", status, task.abort_handle())
        }
        Flow::Anthropic => {
            let login = plasma_provider::anthropic_login_url(&app.anthropic_oauth)
                .map_err(|e| ProtocolError::Retryable(e.to_string()))?;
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
        Flow::Google(oauth, client) => {
            let login = plasma_provider::google_login_url(oauth, client)
                .map_err(|e| ProtocolError::Retryable(e.to_string()))?;
            let status = Arc::new(Mutex::new(Status::Pending));
            let task = {
                let (http, oauth, client, login, creds, name, status) = (
                    app.k.http().clone(),
                    oauth.clone(),
                    client.clone(),
                    login.clone(),
                    app.k.cred_dir().to_owned(),
                    integration.to_owned(),
                    Arc::clone(&status),
                );
                tokio::spawn(async move {
                    let r = tokio::time::timeout(TTL, async {
                        let url = plasma_provider::callback(&oauth, &login).await?;
                        {
                            let mut guard = lock(&status);
                            if !matches!(*guard, Status::Pending) {
                                return Ok(None);
                            }
                            *guard = Status::Exchanging;
                        }
                        plasma_provider::complete_google_login(
                            &http, &oauth, &client, &login, &url, &creds, &name,
                        )
                        .await
                        .map(Some)
                    })
                    .await;
                    let mut guard = lock(&status);
                    match r {
                        Ok(Ok(Some(_))) => *guard = Status::Complete,
                        Ok(Ok(None)) => {}
                        Ok(Err(e)) => *guard = Status::Failed(e.to_string()),
                        Err(_) if matches!(*guard, Status::Pending) => {
                            *guard = Status::Failed("the login expired".into());
                        }
                        Err(_) => {}
                    }
                })
            };
            (
                login,
                plasma_provider::GOOGLE_TERMS_NOTICE,
                status,
                task.abort_handle(),
            )
        }
    };

    let created = events::now();
    let attempt_id = id("login");
    let url = login.url.clone();
    let _prev = lock(&app.login).replace(Attempt {
        id: attempt_id.clone(),
        integration: integration.to_owned(),
        flow,
        login,
        status,
        callback,
    });
    Ok(OAuthAttempt {
        attempt_id,
        url,
        instructions: instructions.into(),
        mode: "code".into(),
        time: AttemptTime {
            created: created as f64,
            expires: (created + 600_000) as f64,
        },
    })
}

pub(super) fn oauth_status(
    app: &App,
    integration: &str,
    attempt: &str,
) -> Result<AttemptStatus, ProtocolError> {
    let cur = lock(&app.login);
    let a = cur
        .as_ref()
        .filter(|a| a.id == attempt && a.integration == integration)
        .ok_or_else(|| not_found(&format!("unknown login attempt {attempt}")))?;
    let (status, message) = match &*lock(&a.status) {
        Status::Pending | Status::Exchanging => ("pending", None),
        Status::Complete => ("complete", None),
        Status::Failed(m) => ("failed", Some(m.clone())),
    };
    Ok(AttemptStatus {
        status: status.into(),
        message,
    })
}

pub(super) async fn complete_oauth(
    app: &App,
    integration: &str,
    attempt: &str,
    code: Option<&str>,
) -> Result<(), ProtocolError> {
    let code = code
        .filter(|c| !c.trim().is_empty())
        .ok_or_else(|| bad_request("code is required"))?;
    let (flow, login, status, callback) = {
        let cur = lock(&app.login);
        let a = cur
            .as_ref()
            .filter(|a| a.id == attempt && a.integration == integration)
            .ok_or_else(|| not_found(&format!("unknown login attempt {attempt}")))?;
        let mut guard = lock(&a.status);
        if !matches!(*guard, Status::Pending) {
            return Err(ProtocolError::Conflict(
                "the login attempt has ended".into(),
            ));
        }
        *guard = Status::Exchanging;
        (
            a.flow.clone(),
            a.login.clone(),
            Arc::clone(&a.status),
            a.callback.clone(),
        )
    };
    struct ResetOnDrop {
        status: Arc<Mutex<Status>>,
        armed: bool,
    }
    impl Drop for ResetOnDrop {
        fn drop(&mut self) {
            if self.armed {
                *lock(&self.status) = Status::Pending;
            }
        }
    }
    let mut reset = ResetOnDrop {
        status: Arc::clone(&status),
        armed: true,
    };
    let http = app.k.http();
    let res = match flow {
        Flow::ChatGpt => {
            plasma_provider::complete_login(http, &app.opts.oauth, &login, code, app.k.cred_dir())
                .await
                .map(|_| ())
        }
        Flow::Anthropic => plasma_provider::complete_anthropic_login(
            http,
            &app.anthropic_oauth,
            &login,
            code,
            app.k.cred_dir(),
        )
        .await
        .map(|_| ()),
        Flow::Google(oauth, client) => plasma_provider::complete_google_login(
            http,
            &oauth,
            &client,
            &login,
            code,
            app.k.cred_dir(),
            integration,
        )
        .await
        .map(|_| ()),
    };
    match res {
        Ok(()) => {
            reset.armed = false;
            callback.abort();
            *lock(&status) = Status::Complete;
            Ok(())
        }
        Err(e) => {
            reset.armed = false;
            *lock(&status) = Status::Pending;
            Err(bad_request(&e.to_string()))
        }
    }
}
