use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::error::Error;
use crate::provider::{Auth, Key, Provider};

const CLIENT: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const ANTHROPIC_CLIENT: &str = "9d1c250a-e61b-44d9-88ed-5944d962f5e";
const REFRESH_MARGIN_MS: u64 = 60_000;
const TIMEOUT: Duration = Duration::from_secs(30);

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Where a subscription OAuth provider logs in. `Default` holds the ChatGPT
/// endpoints and `OAuth::anthropic()` holds Anthropic's; tests point the URLs
/// at a local server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuth {
    pub authorize_url: String,
    pub token_url: String,
    pub redirect: String,
}

impl Default for OAuth {
    fn default() -> Self {
        Self {
            authorize_url: "https://auth.openai.com/oauth/authorize".into(),
            token_url: "https://auth.openai.com/oauth/token".into(),
            redirect: "http://localhost:1455/auth/callback".into(),
        }
    }
}

impl OAuth {
    /// Standard OAuth 2.0 PKCE endpoints for a Claude Pro/Max subscription.
    pub fn anthropic() -> Self {
        Self {
            authorize_url: "https://claude.ai/oauth/authorize".into(),
            token_url: "https://console.anthropic.com/v1/oauth/token".into(),
            redirect: "https://console.anthropic.com/oauth/code/callback".into(),
        }
    }
}

/// One pending login. The browser redirects to a loopback `callback`, or the
/// operator pastes the redirect URL.
#[derive(Clone)]
pub struct Login {
    pub url: String,
    pub verifier: String,
    pub state: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Login")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// A stored subscription token. `Debug` never prints the tokens.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Credential {
    access: String,
    refresh: String,
    expires: u64,
    account: Option<String>,
}

impl Credential {
    /// Unix milliseconds.
    pub fn expires(&self) -> u64 {
        self.expires
    }

    pub fn account(&self) -> Option<&str> {
        self.account.as_deref()
    }

    fn key(&self) -> Key {
        Key::with_account(self.access.clone(), self.account.clone())
    }

    fn anthropic_key(&self) -> Key {
        Key::anthropic_oauth(self.access.clone(), self.account.clone())
    }
}

impl fmt::Debug for Credential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credential")
            .field("expires", &self.expires)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

pub fn login_url(oauth: &OAuth) -> Result<Login, Error> {
    let verifier = verifier()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(random::<32>()?);
    let mut url = Url::parse(&oauth.authorize_url).map_err(|e| Error::Auth(e.to_string()))?;
    url.query_pairs_mut().extend_pairs([
        ("response_type", "code"),
        ("client_id", CLIENT),
        ("redirect_uri", oauth.redirect.as_str()),
        ("scope", "openid profile email offline_access"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("id_token_add_organizations", "true"),
        ("codex_cli_simplified_flow", "true"),
        ("state", state.as_str()),
        ("originator", "opencode"),
    ]);
    Ok(Login {
        url: url.into(),
        verifier,
        state,
    })
}

/// Waits on the redirect's loopback port for the browser callback and returns
/// the redirect URL to pass to `complete_login`. `/cancel` aborts.
pub async fn callback(oauth: &OAuth, login: &Login) -> Result<String, Error> {
    let redirect = Url::parse(&oauth.redirect).map_err(|e| Error::Auth(e.to_string()))?;
    let port = redirect
        .port()
        .ok_or_else(|| Error::Auth("redirect has no loopback port".into()))?;
    let listener = TcpListener::bind(("127.0.0.1", port))
        .await
        .map_err(|e| Error::Auth(format!("cannot listen on port {port}: {e}")))?;
    loop {
        let (mut sock, _) = listener
            .accept()
            .await
            .map_err(|e| Error::Auth(e.to_string()))?;
        let mut buf = Vec::with_capacity(1024);
        let mut tmp = [0u8; 1024];
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let left = deadline.saturating_duration_since(tokio::time::Instant::now());
            if left.is_zero() || buf.len() >= 8192 {
                break;
            }
            match tokio::time::timeout(left, sock.read(&mut tmp)).await {
                Ok(Ok(0)) | Err(_) => break,
                Ok(Ok(n)) => {
                    let take = n.min(8192 - buf.len());
                    buf.extend_from_slice(&tmp[..take]);
                    if buf.windows(2).any(|w| w == b"\r\n") {
                        break;
                    }
                }
                Ok(Err(_)) => {
                    buf.clear();
                    break;
                }
            }
        }
        if buf.is_empty() {
            // Ignore silent browser preconnects or closed probes so they
            // cannot stall the real OAuth redirect.
            continue;
        }
        let head = String::from_utf8_lossy(&buf);
        let req_line = head.lines().next().unwrap_or("");
        let path = req_line.split_whitespace().nth(1).unwrap_or("");
        let parsed = if path.starts_with('/') && !path.starts_with("//") {
            redirect.join(path).ok()
        } else {
            None
        };
        let (status, page, done) = match parsed {
            None => ("400 Bad Request", "Bad request.", None),
            Some(url) if url.path() == "/cancel" => (
                "200 OK",
                "Login cancelled.",
                Some(Err(Error::Auth("login cancelled".into()))),
            ),
            Some(url) if url.path() != redirect.path() => ("404 Not Found", "Not found.", None),
            Some(url) => {
                let valid_state = url
                    .query_pairs()
                    .any(|(k, v)| k == "state" && v == login.state);
                let has_error = url
                    .query_pairs()
                    .any(|(k, _)| k == "error" || k == "error_description");
                match parse_code(url.as_str(), &login.state) {
                    Ok(_) => (
                        "200 OK",
                        "Plasma is logged in. You can close this tab.",
                        Some(Ok(url.to_string())),
                    ),
                    Err(e) if valid_state && has_error => (
                        "400 Bad Request",
                        "Login failed. Return to Plasma.",
                        Some(Err(e)),
                    ),
                    // Ignore stray/spoofed requests with an invalid state or
                    // missing code so they cannot abort an in-progress login.
                    Err(_) => ("400 Bad Request", "Login failed. Return to Plasma.", None),
                }
            }
        };
        let res = format!(
            "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
            page.len()
        );
        let _ = sock.write_all(res.as_bytes()).await;
        let _ = sock.shutdown().await;
        if let Some(r) = done {
            return r;
        }
    }
}

/// `input` is a raw code or the full redirect URL.
pub async fn complete_login(
    http: &reqwest::Client,
    oauth: &OAuth,
    login: &Login,
    input: &str,
    cred_dir: &Path,
) -> Result<Credential, Error> {
    let code = parse_code(input.trim(), &login.state)?;
    let fields = [
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("redirect_uri", oauth.redirect.as_str()),
        ("client_id", CLIENT),
        ("code_verifier", login.verifier.as_str()),
    ];
    let cred = token(http, oauth, &fields, None).await?;
    save(&path(cred_dir), &cred)?;
    Ok(cred)
}

/// Builds an Anthropic OAuth 2.0 PKCE authorize URL for Claude Pro/Max.
pub fn anthropic_login_url(oauth: &OAuth) -> Result<Login, Error> {
    let verifier = verifier()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(random::<32>()?);
    let mut url = Url::parse(&oauth.authorize_url).map_err(|e| Error::Auth(e.to_string()))?;
    url.query_pairs_mut().extend_pairs([
        ("code", "true"),
        ("client_id", ANTHROPIC_CLIENT),
        ("response_type", "code"),
        ("redirect_uri", oauth.redirect.as_str()),
        ("scope", "org:create_api_key user:profile user:inference"),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", state.as_str()),
    ]);
    Ok(Login {
        url: url.into(),
        verifier,
        state,
    })
}

/// Completes an Anthropic OAuth login from a pasted `code#state`, callback URL,
/// or raw authorization code, saving `<cred_dir>/anthropic.toml`.
pub async fn complete_anthropic_login(
    http: &reqwest::Client,
    oauth: &OAuth,
    login: &Login,
    input: &str,
    cred_dir: &Path,
) -> Result<Credential, Error> {
    let (code, state) = parse_anthropic_code(input.trim(), &login.state)?;
    let body = serde_json::json!({
        "code": code,
        "state": state,
        "grant_type": "authorization_code",
        "client_id": ANTHROPIC_CLIENT,
        "redirect_uri": oauth.redirect,
        "code_verifier": login.verifier,
    });
    let cred = anthropic_token(http, oauth, &body, None).await?;
    save(&anthropic_path(cred_dir), &cred)?;
    remove_if_exists(&cred_dir.join("anthropic"))?;
    Ok(cred)
}

/// Stores a provider's API key in `<cred_dir>/<provider>`, readable only by the user.
pub fn save_key(cred_dir: &Path, provider: &str, key: &str) -> Result<(), Error> {
    std::fs::create_dir_all(cred_dir).map_err(|e| io(cred_dir, e))?;
    let p = cred_dir.join(provider);
    write_atomic_private(&p, key.trim().as_bytes())?;
    remove_if_exists(&cred_dir.join(format!("{provider}.toml")))
}

pub fn credential(cred_dir: &Path) -> Result<Credential, Error> {
    stored(&path(cred_dir), "chatgpt")
}

pub fn anthropic_credential(cred_dir: &Path) -> Result<Credential, Error> {
    stored(&anthropic_path(cred_dir), "anthropic")
}

pub fn logout(cred_dir: &Path) -> Result<(), Error> {
    remove_if_exists(&path(cred_dir))
}

/// Removes both API key and OAuth token files for `provider`, if present.
pub fn logout_provider(cred_dir: &Path, provider: &str) -> Result<(), Error> {
    remove_if_exists(&cred_dir.join(provider))?;
    remove_if_exists(&cred_dir.join(format!("{provider}.toml")))
}

fn remove_if_exists(p: &Path) -> Result<(), Error> {
    match std::fs::remove_file(p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(p, e)),
        _ => Ok(()),
    }
}

/// The stored access token, refreshed and saved first when it expires within
/// a minute.
/// Refreshes are serialized process-wide: a refresh token is single-use, so
/// a second caller reads the token the first one saved.
pub async fn access(http: &reqwest::Client, oauth: &OAuth, cred_dir: &Path) -> Result<Key, Error> {
    static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let p = path(cred_dir);
    let cur = stored(&p, "chatgpt")?;
    if cur.expires > now_ms() + REFRESH_MARGIN_MS {
        return Ok(cur.key());
    }
    let _refresh = REFRESH.lock().await;
    let cur = stored(&p, "chatgpt")?;
    if cur.expires > now_ms() + REFRESH_MARGIN_MS {
        return Ok(cur.key());
    }
    let fields = [
        ("grant_type", "refresh_token"),
        ("refresh_token", cur.refresh.as_str()),
        ("client_id", CLIENT),
    ];
    let next = match token(http, oauth, &fields, Some(&cur)).await {
        Ok(next) => next,
        Err(err) => {
            if let Ok(fresh) = stored(&p, "chatgpt")
                && refreshed_by_peer(&cur, &fresh)
            {
                return Ok(fresh.key());
            }
            return Err(err);
        }
    };
    save(&p, &next)?;
    Ok(next.key())
}

/// The stored Anthropic OAuth access token, refreshed and saved first when it
/// expires within a minute.
pub async fn anthropic_access(
    http: &reqwest::Client,
    oauth: &OAuth,
    cred_dir: &Path,
) -> Result<Key, Error> {
    static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let p = anthropic_path(cred_dir);
    let cur = stored(&p, "anthropic")?;
    if cur.expires > now_ms() + REFRESH_MARGIN_MS {
        return Ok(cur.anthropic_key());
    }
    let _refresh = REFRESH.lock().await;
    let cur = stored(&p, "anthropic")?;
    if cur.expires > now_ms() + REFRESH_MARGIN_MS {
        return Ok(cur.anthropic_key());
    }
    let body = serde_json::json!({
        "grant_type": "refresh_token",
        "refresh_token": cur.refresh,
        "client_id": ANTHROPIC_CLIENT,
    });
    let next = match anthropic_token(http, oauth, &body, Some(&cur)).await {
        Ok(next) => next,
        Err(err) => {
            if let Ok(fresh) = stored(&p, "anthropic")
                && refreshed_by_peer(&cur, &fresh)
            {
                return Ok(fresh.anthropic_key());
            }
            return Err(err);
        }
    };
    save(&p, &next)?;
    Ok(next.anthropic_key())
}

/// True when another process already rotated or refreshed the stored
/// credential while this process's single-use refresh was in flight.
fn refreshed_by_peer(cur: &Credential, fresh: &Credential) -> bool {
    fresh.expires > now_ms() + REFRESH_MARGIN_MS
        || ((fresh.access != cur.access || fresh.refresh != cur.refresh)
            && fresh.expires > cur.expires
            && fresh.expires > now_ms())
}

fn stored(p: &Path, name: &str) -> Result<Credential, Error> {
    let text = std::fs::read_to_string(p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => Error::Auth(format!("{name} is not logged in")),
        _ => io(p, e),
    })?;
    toml::from_str(&text).map_err(|_| io(p, "invalid credential TOML"))
}

/// Resolves the credential a provider sends: none, an API key, or a
/// subscription OAuth token refreshed on demand.
pub async fn key(
    http: &reqwest::Client,
    provider: &Provider,
    cred_dir: &Path,
) -> Result<Option<Key>, Error> {
    match &provider.auth {
        Auth::ChatGpt => access(http, &OAuth::default(), cred_dir).await.map(Some),
        Auth::Anthropic => {
            if anthropic_credential(cred_dir).is_ok() {
                anthropic_access(http, &OAuth::anthropic(), cred_dir)
                    .await
                    .map(Some)
            } else {
                provider.api_key(cred_dir)
            }
        }
        _ => provider.api_key(cred_dir),
    }
}

#[derive(Deserialize)]
struct Tokens {
    access_token: String,
    refresh_token: Option<String>,
    id_token: Option<String>,
    expires_in: Option<u64>,
}

async fn token(
    http: &reqwest::Client,
    oauth: &OAuth,
    fields: &[(&str, &str)],
    prev: Option<&Credential>,
) -> Result<Credential, Error> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .finish();
    let res = http
        .post(&oauth.token_url)
        .timeout(TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")))
        .body(body)
        .send()
        .await?;
    if !res.status().is_success() {
        let status = res.status().as_u16();
        let detail = oauth_error_detail(res).await;
        return Err(Error::Auth(format!(
            "chatgpt token request failed: HTTP {status}{detail}"
        )));
    }
    let t: Tokens = res.json().await?;
    let account = t
        .id_token
        .as_deref()
        .and_then(account_id)
        .or_else(|| account_id(&t.access_token))
        .or_else(|| prev.and_then(|p| p.account.clone()));
    Ok(Credential {
        refresh: t
            .refresh_token
            .or_else(|| prev.map(|p| p.refresh.clone()))
            .ok_or_else(|| Error::Auth("token response has no refresh token".into()))?,
        access: t.access_token,
        expires: now_ms() + t.expires_in.unwrap_or(3600) * 1000,
        account,
    })
}

async fn anthropic_token(
    http: &reqwest::Client,
    oauth: &OAuth,
    body: &Value,
    prev: Option<&Credential>,
) -> Result<Credential, Error> {
    let res = http
        .post(&oauth.token_url)
        .timeout(TIMEOUT)
        .header("content-type", "application/json")
        .header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")))
        .json(body)
        .send()
        .await?;
    if !res.status().is_success() {
        let status = res.status().as_u16();
        let detail = oauth_error_detail(res).await;
        return Err(Error::Auth(format!(
            "anthropic token request failed: HTTP {status}{detail}"
        )));
    }
    let t: Tokens = res.json().await?;
    Ok(Credential {
        refresh: t
            .refresh_token
            .or_else(|| prev.map(|p| p.refresh.clone()))
            .ok_or_else(|| Error::Auth("token response has no refresh token".into()))?,
        access: t.access_token,
        expires: now_ms() + t.expires_in.unwrap_or(3600) * 1000,
        account: prev.and_then(|p| p.account.clone()),
    })
}

/// Extracts only the RFC 6749 `error` / `error_description` fields from a
/// failed OAuth token response so diagnostics stay actionable without leaking
/// arbitrary response payloads.
async fn oauth_error_detail(res: reqwest::Response) -> String {
    let Ok(text) = res.text().await else {
        return String::new();
    };
    let bounded: String = text.chars().take(4096).collect();
    let Ok(v) = serde_json::from_str::<Value>(&bounded) else {
        return String::new();
    };
    let code = v.get("error").and_then(Value::as_str);
    let desc = v.get("error_description").and_then(Value::as_str);
    match (code, desc) {
        (Some(c), Some(d)) if !d.is_empty() => format!(" ({c}: {d})"),
        (Some(c), _) if !c.is_empty() => format!(" ({c})"),
        (_, Some(d)) if !d.is_empty() => format!(" ({d})"),
        _ => String::new(),
    }
}

fn parse_anthropic_code(input: &str, expected_state: &str) -> Result<(String, String), Error> {
    if input.is_empty() {
        return Err(Error::Auth("missing authorization code".into()));
    }
    if let Ok(url) = Url::parse(input) {
        let get = |k: &str| {
            url.query_pairs()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.into_owned())
        };
        if let Some(err) = get("error_description").or_else(|| get("error")) {
            return Err(Error::Auth(err));
        }
        let state = match get("state") {
            Some(s) if s != expected_state => {
                return Err(Error::Auth("invalid OAuth state".into()));
            }
            Some(s) => s,
            None => expected_state.to_owned(),
        };
        let code = get("code")
            .filter(|c| !c.is_empty())
            .ok_or_else(|| Error::Auth("missing authorization code".into()))?;
        return Ok((code, state));
    }
    if let Some((code, state)) = input.split_once('#') {
        let code = code.trim();
        let state = state.trim();
        if code.is_empty() {
            return Err(Error::Auth("missing authorization code".into()));
        }
        if !state.is_empty() && state != expected_state {
            return Err(Error::Auth("invalid OAuth state".into()));
        }
        let state = if state.is_empty() {
            expected_state.to_owned()
        } else {
            state.to_owned()
        };
        return Ok((code.to_owned(), state));
    }
    Ok((input.to_owned(), expected_state.to_owned()))
}

fn parse_code(input: &str, state: &str) -> Result<String, Error> {
    let Ok(url) = Url::parse(input) else {
        return if input.is_empty() {
            Err(Error::Auth("missing authorization code".into()))
        } else {
            Ok(input.to_owned())
        };
    };
    let get = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    if let Some(err) = get("error_description").or_else(|| get("error")) {
        return Err(Error::Auth(err));
    }
    if get("state").as_deref() != Some(state) {
        return Err(Error::Auth("invalid OAuth state".into()));
    }
    get("code")
        .filter(|c| !c.is_empty())
        .ok_or_else(|| Error::Auth("missing authorization code".into()))
}

fn account_id(jwt: &str) -> Option<String> {
    let claims: Value =
        serde_json::from_slice(&URL_SAFE_NO_PAD.decode(jwt.split('.').nth(1)?).ok()?).ok()?;
    [
        "/chatgpt_account_id",
        "/https:~1~1api.openai.com~1auth/chatgpt_account_id",
        "/organizations/0/id",
    ]
    .iter()
    .find_map(|p| claims.pointer(p)?.as_str().map(str::to_owned))
}

fn verifier() -> Result<String, Error> {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    Ok(random::<43>()?
        .iter()
        .map(|b| char::from(CHARS[usize::from(*b) % CHARS.len()]))
        .collect())
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| Error::Auth(e.to_string()))?;
    Ok(buf)
}

fn path(dir: &Path) -> PathBuf {
    dir.join("chatgpt.toml")
}

fn anthropic_path(dir: &Path) -> PathBuf {
    dir.join("anthropic.toml")
}

fn save(p: &Path, cred: &Credential) -> Result<(), Error> {
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let body = toml::to_string(cred).map_err(|e| io(p, e))?;
    write_atomic_private(p, body.as_bytes())
}

fn write_atomic_private(p: &Path, body: &[u8]) -> Result<(), Error> {
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("cred");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = p.with_file_name(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    if let Err(e) = write_private(&tmp, body) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(&tmp, e));
    }
    if let Err(e) = std::fs::rename(&tmp, p) {
        let _ = std::fs::remove_file(&tmp);
        return Err(io(p, e));
    }
    Ok(())
}

#[cfg(unix)]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(body)
}

#[cfg(not(unix))]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(p)?;
    f.write_all(body)
}

fn io(p: &Path, e: impl fmt::Display) -> Error {
    Error::Auth(format!("{}: {e}", p.display()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
