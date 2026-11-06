use std::fmt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

use crate::cell::{Auth, Cell, Key, Subscription};
use crate::error::Error;

const CLAUDE_CLIENT: &str = "9d1c250a-e61b-44d9-88ed-5944d1962f5e";
const CHATGPT_CLIENT: &str = "app_EMoamEEZ73f0CkXaXp7hrann";
const REFRESH_MARGIN_MS: u64 = 60_000;
const TIMEOUT: Duration = Duration::from_secs(30);

/// Where a subscription logs in. `new` holds the real endpoints; tests point
/// the URLs at a local server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuth {
    pub sub: Subscription,
    pub authorize_url: String,
    pub token_url: String,
    pub redirect: String,
}

impl OAuth {
    pub fn new(sub: Subscription) -> Self {
        match sub {
            Subscription::Claude => Self {
                sub,
                authorize_url: "https://claude.ai/oauth/authorize".into(),
                token_url: "https://console.anthropic.com/v1/oauth/token".into(),
                redirect: "https://console.anthropic.com/oauth/code/callback".into(),
            },
            Subscription::ChatGpt => Self {
                sub,
                authorize_url: "https://auth.openai.com/oauth/authorize".into(),
                token_url: "https://auth.openai.com/oauth/token".into(),
                redirect: "http://localhost:1455/auth/callback".into(),
            },
        }
    }
}

/// One pending login. Claude shows a code to paste (`code#state`); ChatGPT
/// redirects to a loopback `callback`, or the operator pastes the redirect URL.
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
        Key {
            secret: self.access.clone(),
            account: self.account.clone(),
        }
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
    let (state, params) = match oauth.sub {
        Subscription::Claude => (
            verifier.clone(),
            vec![
                ("code", "true"),
                ("client_id", CLAUDE_CLIENT),
                ("response_type", "code"),
                ("redirect_uri", oauth.redirect.as_str()),
                ("scope", "org:create_api_key user:profile user:inference"),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
            ],
        ),
        Subscription::ChatGpt => (
            URL_SAFE_NO_PAD.encode(random::<32>()?),
            vec![
                ("response_type", "code"),
                ("client_id", CHATGPT_CLIENT),
                ("redirect_uri", oauth.redirect.as_str()),
                ("scope", "openid profile email offline_access"),
                ("code_challenge", challenge.as_str()),
                ("code_challenge_method", "S256"),
                ("id_token_add_organizations", "true"),
                ("codex_cli_simplified_flow", "true"),
            ],
        ),
    };
    let mut url = Url::parse(&oauth.authorize_url).map_err(|e| Error::Auth(e.to_string()))?;
    url.query_pairs_mut()
        .extend_pairs(params)
        .append_pair("state", &state);
    if oauth.sub == Subscription::ChatGpt {
        url.query_pairs_mut().append_pair("originator", "opencode");
    }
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
        let mut buf = vec![0u8; 8192];
        let n = sock
            .read(&mut buf)
            .await
            .map_err(|e| Error::Auth(e.to_string()))?;
        let head = String::from_utf8_lossy(&buf[..n]);
        let path = head.split_whitespace().nth(1).unwrap_or("/");
        let url = redirect
            .join(path)
            .map_err(|e| Error::Auth(e.to_string()))?;
        let (status, page, done) = if url.path() == "/cancel" {
            (
                "200 OK",
                "Login cancelled.",
                Some(Err(Error::Auth("login cancelled".into()))),
            )
        } else if url.path() != redirect.path() {
            ("404 Not Found", "Not found.", None)
        } else {
            match parse_code(url.as_str(), &login.state) {
                Ok(_) => (
                    "200 OK",
                    "Plasma is logged in. You can close this tab.",
                    Some(Ok(url.to_string())),
                ),
                Err(e) => (
                    "400 Bad Request",
                    "Login failed. Return to Plasma.",
                    Some(Err(e)),
                ),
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

/// `input` is a raw code, Claude's `code#state`, or the full redirect URL.
pub async fn complete_login(
    http: &reqwest::Client,
    oauth: &OAuth,
    login: &Login,
    input: &str,
    cred_dir: &Path,
) -> Result<Credential, Error> {
    let code = parse_code(input.trim(), &login.state)?;
    let fields = match oauth.sub {
        Subscription::Claude => vec![
            ("code", code.as_str()),
            ("state", login.state.as_str()),
            ("grant_type", "authorization_code"),
            ("client_id", CLAUDE_CLIENT),
            ("redirect_uri", oauth.redirect.as_str()),
            ("code_verifier", login.verifier.as_str()),
        ],
        Subscription::ChatGpt => vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", oauth.redirect.as_str()),
            ("client_id", CHATGPT_CLIENT),
            ("code_verifier", login.verifier.as_str()),
        ],
    };
    let cred = token(http, oauth, &fields, None).await?;
    save(&path(cred_dir, oauth.sub), &cred)?;
    Ok(cred)
}

pub fn logout(sub: Subscription, cred_dir: &Path) -> Result<(), Error> {
    let p = path(cred_dir, sub);
    match std::fs::remove_file(&p) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io(&p, e)),
        _ => Ok(()),
    }
}

/// The stored access token, refreshed and saved first when it expires within
/// a minute.
pub async fn access(http: &reqwest::Client, oauth: &OAuth, cred_dir: &Path) -> Result<Key, Error> {
    let p = path(cred_dir, oauth.sub);
    let text = std::fs::read_to_string(&p).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => {
            Error::Auth(format!("{} is not logged in", name(oauth.sub)))
        }
        _ => io(&p, e),
    })?;
    let cur: Credential = serde_json::from_str(&text).map_err(|e| io(&p, e))?;
    if cur.expires > now_ms() + REFRESH_MARGIN_MS {
        return Ok(cur.key());
    }
    let client = match oauth.sub {
        Subscription::Claude => CLAUDE_CLIENT,
        Subscription::ChatGpt => CHATGPT_CLIENT,
    };
    let fields = [
        ("grant_type", "refresh_token"),
        ("refresh_token", cur.refresh.as_str()),
        ("client_id", client),
    ];
    let next = token(http, oauth, &fields, Some(&cur)).await?;
    save(&p, &next)?;
    Ok(next.key())
}

/// Resolves the credential a cell sends: none, an API key, or a subscription
/// token refreshed on demand.
pub async fn key(
    http: &reqwest::Client,
    cell: &Cell,
    cred_dir: &Path,
) -> Result<Option<Key>, Error> {
    match &cell.auth {
        Auth::Subscription(s) => access(http, &OAuth::new(*s), cred_dir).await.map(Some),
        _ => cell.api_key(cred_dir),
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
    let rb = http.post(&oauth.token_url).timeout(TIMEOUT);
    let rb = match oauth.sub {
        Subscription::Claude => {
            let body: serde_json::Map<String, Value> = fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), json!(v)))
                .collect();
            rb.json(&body)
        }
        Subscription::ChatGpt => rb
            .header("content-type", "application/x-www-form-urlencoded")
            .header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")))
            .body(
                url::form_urlencoded::Serializer::new(String::new())
                    .extend_pairs(fields)
                    .finish(),
            ),
    };
    let res = rb.send().await?;
    if !res.status().is_success() {
        return Err(Error::Auth(format!(
            "{} token request failed: HTTP {}",
            name(oauth.sub),
            res.status().as_u16()
        )));
    }
    let t: Tokens = res.json().await?;
    let account = match oauth.sub {
        Subscription::ChatGpt => t
            .id_token
            .as_deref()
            .and_then(account_id)
            .or_else(|| account_id(&t.access_token))
            .or_else(|| prev.and_then(|p| p.account.clone())),
        Subscription::Claude => None,
    };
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

fn parse_code(input: &str, state: &str) -> Result<String, Error> {
    let (code, got) = match Url::parse(input) {
        Ok(url) => {
            let get = |k: &str| {
                url.query_pairs()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.into_owned())
            };
            if let Some(err) = get("error_description").or_else(|| get("error")) {
                return Err(Error::Auth(err));
            }
            (
                get("code").ok_or_else(|| Error::Auth("missing authorization code".into()))?,
                get("state"),
            )
        }
        Err(_) => match input.split_once('#') {
            Some((c, s)) => (c.to_owned(), Some(s.to_owned())),
            None => (input.to_owned(), None),
        },
    };
    if code.is_empty() {
        return Err(Error::Auth("missing authorization code".into()));
    }
    if got.is_some_and(|s| s != state) {
        return Err(Error::Auth("invalid OAuth state".into()));
    }
    Ok(code)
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

fn name(sub: Subscription) -> &'static str {
    match sub {
        Subscription::Claude => "claude",
        Subscription::ChatGpt => "chatgpt",
    }
}

fn path(dir: &Path, sub: Subscription) -> PathBuf {
    dir.join(format!("{}.json", name(sub)))
}

fn save(p: &Path, cred: &Credential) -> Result<(), Error> {
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let tmp = p.with_extension("json.tmp");
    let body = serde_json::to_vec(cred).map_err(|e| io(p, e))?;
    write_private(&tmp, &body).map_err(|e| io(&tmp, e))?;
    std::fs::rename(&tmp, p).map_err(|e| io(p, e))
}

#[cfg(unix)]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(p)?;
    f.write_all(body)
}

#[cfg(not(unix))]
fn write_private(p: &Path, body: &[u8]) -> std::io::Result<()> {
    std::fs::write(p, body)
}

fn io(p: &Path, e: impl fmt::Display) -> Error {
    Error::Auth(format!("{}: {e}", p.display()))
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}
