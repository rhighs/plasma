use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use reqwest::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::Url;

const SKEW: u64 = 60;
const STEP: Duration = Duration::from_secs(15);
pub(crate) const LOGIN_WAIT: Duration = Duration::from_secs(300);
/// A browser can open a connection to the redirect port and send nothing.
const REQUEST_WAIT: Duration = Duration::from_secs(2);

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    endpoint: String,
    client_id: String,
    client_secret: Option<String>,
    token_endpoint: String,
    resource: String,
    access: String,
    refresh: Option<String>,
    expires: Option<u64>,
}

pub(crate) enum Refresh {
    Ok,
    Transient(String),
    Gone,
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn slug(name: &str) -> String {
    name.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn file(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("mcp-oauth-{}.toml", slug(name)))
}

pub(crate) fn forget(dir: &Path, name: &str) {
    let _ = std::fs::remove_file(file(dir, name));
}

fn read(p: &Path, endpoint: &str) -> Option<Saved> {
    let saved: Saved = toml::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    (saved.endpoint == endpoint).then_some(saved)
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

fn write(p: &Path, s: &Saved) -> std::io::Result<()> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    static SAVES: AtomicU64 = AtomicU64::new(0);
    let tmp = p.with_extension(format!(
        "toml.{}.{}.tmp",
        std::process::id(),
        SAVES.fetch_add(1, Ordering::Relaxed)
    ));
    write_private(
        &tmp,
        toml::to_string(s)
            .map_err(std::io::Error::other)?
            .as_bytes(),
    )?;
    std::fs::rename(&tmp, p)
}

/// One server's login: the tokens on disk, refreshed one caller at a time so
/// a rotating refresh token is never spent twice.
pub(crate) struct Auth {
    path: PathBuf,
    endpoint: String,
    http: Client,
    saved: Mutex<Option<Saved>>,
    gate: tokio::sync::Mutex<()>,
}

impl Auth {
    pub(crate) fn open(dir: &Path, name: &str, endpoint: &str, http: Client) -> Self {
        let path = file(dir, name);
        Self {
            saved: Mutex::new(read(&path, endpoint)),
            path,
            endpoint: endpoint.to_owned(),
            http,
            gate: tokio::sync::Mutex::new(()),
        }
    }

    fn saved(&self) -> MutexGuard<'_, Option<Saved>> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn token(&self) -> Option<String> {
        self.saved().as_ref().map(|s| s.access.clone())
    }

    pub(crate) fn expiring(&self) -> bool {
        self.saved()
            .as_ref()
            .and_then(|s| s.expires)
            .is_some_and(|e| e <= now() + SKEW)
    }

    fn install(&self, s: Saved) {
        let _ = write(&self.path, &s);
        *self.saved() = Some(s);
    }

    pub(crate) fn forget(&self) {
        let _ = std::fs::remove_file(&self.path);
        *self.saved() = None;
    }

    /// Replaces `stale`, the access token a request was refused with. When the
    /// file already holds a newer one, another caller or process got there
    /// first and nothing is spent. A transient failure keeps the login.
    pub(crate) async fn refresh(&self, stale: &str) -> Refresh {
        let _turn = self.gate.lock().await;
        let Some(cur) = read(&self.path, &self.endpoint) else {
            *self.saved() = None;
            return Refresh::Gone;
        };
        if cur.access != stale {
            *self.saved() = Some(cur);
            return Refresh::Ok;
        }
        let Some(rt) = cur.refresh.clone() else {
            self.forget();
            return Refresh::Gone;
        };
        let mut form = vec![
            ("grant_type", "refresh_token"),
            ("refresh_token", rt.as_str()),
            ("client_id", cur.client_id.as_str()),
            ("resource", cur.resource.as_str()),
        ];
        if let Some(secret) = &cur.client_secret {
            form.push(("client_secret", secret));
        }
        match token_request(&self.http, &cur.token_endpoint, &form).await {
            Ok(t) => {
                self.install(Saved {
                    access: t.access,
                    refresh: t.refresh.or(Some(rt)),
                    expires: t.expires_in.map(|n| now() + n),
                    ..cur
                });
                Refresh::Ok
            }
            Err(Failed::Rejected(_)) => {
                // Another process may have spent the refresh token first and
                // saved the new ones.
                match read(&self.path, &self.endpoint).filter(|n| n.access != cur.access) {
                    Some(n) => {
                        *self.saved() = Some(n);
                        Refresh::Ok
                    }
                    None => {
                        self.forget();
                        Refresh::Gone
                    }
                }
            }
            Err(Failed::Transient(m)) => Refresh::Transient(m),
        }
    }
}

struct Tokens {
    access: String,
    refresh: Option<String>,
    expires_in: Option<u64>,
}

enum Failed {
    Rejected(String),
    Transient(String),
}

fn form(pairs: &[(&str, &str)]) -> String {
    url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(pairs)
        .finish()
}

async fn token_request(
    http: &Client,
    endpoint: &str,
    pairs: &[(&str, &str)],
) -> Result<Tokens, Failed> {
    let res = http
        .post(endpoint)
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ACCEPT, "application/json")
        .body(form(pairs))
        .timeout(STEP)
        .send()
        .await
        .map_err(|e| Failed::Transient(e.to_string()))?;
    let status = res.status();
    let body: Value = res
        .text()
        .await
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
        return Err(Failed::Transient(format!("HTTP {}", status.as_u16())));
    }
    if !status.is_success() {
        let why = body["error_description"]
            .as_str()
            .or_else(|| body["error"].as_str())
            .unwrap_or("the token request was refused");
        return Err(Failed::Rejected(format!("HTTP {}: {why}", status.as_u16())));
    }
    let access = body["access_token"]
        .as_str()
        .filter(|t| !t.is_empty())
        .ok_or_else(|| Failed::Transient("the token response has no access_token".into()))?;
    Ok(Tokens {
        access: access.to_owned(),
        refresh: body["refresh_token"].as_str().map(str::to_owned),
        expires_in: body["expires_in"].as_u64(),
    })
}

/// The value of `key` in a `WWW-Authenticate` challenge.
pub(crate) fn param(challenge: &str, key: &str) -> Option<String> {
    let pat = format!("{key}=");
    let mut from = 0;
    while let Some(i) = challenge[from..].find(&pat) {
        let at = from + i;
        let edge = at == 0 || matches!(challenge.as_bytes()[at - 1], b' ' | b',');
        let rest = &challenge[at + pat.len()..];
        if edge {
            return Some(match rest.strip_prefix('"') {
                Some(q) => q.split('"').next().unwrap_or("").to_owned(),
                None => rest.split([',', ' ']).next().unwrap_or("").to_owned(),
            });
        }
        from = at + pat.len();
    }
    None
}

async fn get_json(http: &Client, url: &str) -> Option<Value> {
    let res = http
        .get(url)
        .header(ACCEPT, "application/json")
        .timeout(STEP)
        .send()
        .await
        .ok()?;
    if !res.status().is_success() {
        return None;
    }
    serde_json::from_str(&res.text().await.ok()?).ok()
}

struct Meta {
    authorize: String,
    token: String,
    register: Option<String>,
    scope: Option<String>,
    resource: String,
}

fn trimmed(p: &str) -> &str {
    p.trim_end_matches('/')
}

/// Protected-resource metadata (RFC 9728), then the authorization server's
/// (RFC 8414, or OpenID configuration).
async fn discover(http: &Client, server: &str, challenge: &str) -> Result<Meta, String> {
    let su = Url::parse(server).map_err(|e| e.to_string())?;
    let origin = su.origin().ascii_serialization();
    let path = trimmed(su.path()).to_owned();
    let mut guesses: Vec<String> = param(challenge, "resource_metadata").into_iter().collect();
    guesses.push(format!(
        "{origin}/.well-known/oauth-protected-resource{path}"
    ));
    guesses.push(format!("{origin}/.well-known/oauth-protected-resource"));
    let mut found = None;
    for g in &guesses {
        if let Some(v) = get_json(http, g).await {
            found = Some(v);
            break;
        }
    }
    let issuer = found
        .as_ref()
        .and_then(|v| v["authorization_servers"].get(0))
        .and_then(Value::as_str)
        .unwrap_or(&origin)
        .to_owned();
    let iu = Url::parse(&issuer).map_err(|e| e.to_string())?;
    let (io, ip) = (
        iu.origin().ascii_serialization(),
        trimmed(iu.path()).to_owned(),
    );
    let mut guesses = vec![
        format!("{io}/.well-known/oauth-authorization-server{ip}"),
        format!("{io}/.well-known/openid-configuration{ip}"),
    ];
    if !ip.is_empty() {
        guesses.push(format!("{io}{ip}/.well-known/openid-configuration"));
    }
    let mut meta = None;
    for g in &guesses {
        if let Some(v) = get_json(http, g).await {
            meta = Some(v);
            break;
        }
    }
    let m = meta.ok_or_else(|| format!("{issuer} publishes no authorization server metadata"))?;
    let field = |k: &str| m[k].as_str().map(str::to_owned);
    let authorize = field("authorization_endpoint")
        .ok_or("the authorization server has no authorization_endpoint")?;
    let token = field("token_endpoint").ok_or("the authorization server has no token_endpoint")?;
    if let Some(methods) = m["code_challenge_methods_supported"].as_array()
        && !methods.iter().any(|x| x == "S256")
    {
        return Err("the authorization server does not support PKCE S256".into());
    }
    Ok(Meta {
        authorize,
        token,
        register: field("registration_endpoint"),
        scope: param(challenge, "scope"),
        resource: found
            .as_ref()
            .and_then(|v| v["resource"].as_str())
            .map_or_else(|| server.to_owned(), str::to_owned),
    })
}

/// An endpoint the authorization server names, which must be plain web.
fn web(u: &str) -> Result<Url, String> {
    let url = Url::parse(u).map_err(|e| format!("{u}: {e}"))?;
    if matches!(url.scheme(), "http" | "https") {
        Ok(url)
    } else {
        Err(format!("{u} is not an http(s) URL"))
    }
}

async fn register(
    http: &Client,
    endpoint: &str,
    redirect: &str,
) -> Result<(String, Option<String>), String> {
    let body = json!({
        "client_name": "plasma",
        "redirect_uris": [redirect],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let res = http
        .post(endpoint)
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json")
        .body(body.to_string())
        .timeout(STEP)
        .send()
        .await
        .map_err(|e| format!("client registration failed: {e}"))?;
    let status = res.status();
    let v: Value = res
        .text()
        .await
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null);
    let id = v["client_id"].as_str().filter(|_| status.is_success());
    match id {
        Some(id) => Ok((
            id.to_owned(),
            v["client_secret"].as_str().map(str::to_owned),
        )),
        None => Err(format!(
            "client registration was refused (HTTP {})",
            status.as_u16()
        )),
    }
}

fn random<const N: usize>() -> Result<[u8; N], String> {
    let mut buf = [0u8; N];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

/// A login waiting for the browser to come back to the loopback port.
pub(crate) struct Flow {
    listener: TcpListener,
    meta: Meta,
    client_id: String,
    secret: Option<String>,
    redirect: String,
    verifier: String,
    state: String,
}

/// Binds the loopback port, registers a client and builds the URL to open.
pub(crate) async fn begin(
    http: &Client,
    server: &str,
    challenge: &str,
) -> Result<(String, Flow), String> {
    let meta = discover(http, server, challenge).await?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("cannot listen for the login callback: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let registration = meta
        .register
        .as_deref()
        .ok_or("the server offers no dynamic client registration, which plasma needs")?;
    web(&meta.token)?;
    let (client_id, secret) = register(http, web(registration)?.as_str(), &redirect).await?;
    let verifier = URL_SAFE_NO_PAD.encode(random::<48>()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(random::<24>()?);
    let mut url = web(&meta.authorize)?;
    {
        let mut q = url.query_pairs_mut();
        q.extend_pairs([
            ("response_type", "code"),
            ("client_id", client_id.as_str()),
            ("redirect_uri", redirect.as_str()),
            ("code_challenge", challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("state", state.as_str()),
            ("resource", meta.resource.as_str()),
        ]);
        if let Some(s) = &meta.scope {
            q.append_pair("scope", s);
        }
    }
    let flow = Flow {
        listener,
        meta,
        client_id,
        secret,
        redirect,
        verifier,
        state,
    };
    Ok((url.into(), flow))
}

async fn answer(sock: &mut tokio::net::TcpStream, status: &str, page: &str) {
    let res = format!(
        "HTTP/1.1 {status}\r\ncontent-type: text/html; charset=utf-8\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{page}",
        page.len()
    );
    let _ = sock.write_all(res.as_bytes()).await;
    let _ = sock.shutdown().await;
}

impl Flow {
    async fn callback(&self) -> Result<String, String> {
        loop {
            let (mut sock, _) = self.listener.accept().await.map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 8192];
            let Ok(Ok(n)) = tokio::time::timeout(REQUEST_WAIT, sock.read(&mut buf)).await else {
                continue;
            };
            let head = String::from_utf8_lossy(&buf[..n]);
            let target = head.split_whitespace().nth(1).unwrap_or("/");
            let Ok(url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
                answer(&mut sock, "400 Bad Request", "Bad request.").await;
                continue;
            };
            if url.path() != "/callback" {
                answer(&mut sock, "404 Not Found", "Not found.").await;
                continue;
            }
            let q = |k: &str| {
                url.query_pairs()
                    .find(|(n, _)| n == k)
                    .map(|(_, v)| v.into_owned())
            };
            if let Some(e) = q("error") {
                answer(
                    &mut sock,
                    "400 Bad Request",
                    "Login failed. Return to Plasma.",
                )
                .await;
                return Err(q("error_description").unwrap_or(e));
            }
            if q("state").as_deref() != Some(self.state.as_str()) {
                answer(
                    &mut sock,
                    "400 Bad Request",
                    "Login failed. Return to Plasma.",
                )
                .await;
                return Err("the login callback carried the wrong state".into());
            }
            let Some(code) = q("code") else {
                answer(
                    &mut sock,
                    "400 Bad Request",
                    "Login failed. Return to Plasma.",
                )
                .await;
                return Err("the login callback carried no code".into());
            };
            answer(
                &mut sock,
                "200 OK",
                "Plasma is logged in. You can close this tab.",
            )
            .await;
            return Ok(code);
        }
    }

    /// Waits for the browser, trades the code for tokens and saves them.
    pub(crate) async fn finish(self, http: &Client, auth: &Auth) -> Result<(), String> {
        let code = tokio::time::timeout(LOGIN_WAIT, self.callback())
            .await
            .map_err(|_| "the login was not completed in time".to_owned())??;
        let mut pairs = vec![
            ("grant_type", "authorization_code"),
            ("code", code.as_str()),
            ("redirect_uri", self.redirect.as_str()),
            ("client_id", self.client_id.as_str()),
            ("code_verifier", self.verifier.as_str()),
            ("resource", self.meta.resource.as_str()),
        ];
        if let Some(s) = &self.secret {
            pairs.push(("client_secret", s));
        }
        let t = token_request(http, &self.meta.token, &pairs)
            .await
            .map_err(|e| match e {
                Failed::Rejected(m) | Failed::Transient(m) => format!("token exchange failed: {m}"),
            })?;
        auth.install(Saved {
            endpoint: auth.endpoint.clone(),
            client_id: self.client_id,
            client_secret: self.secret,
            token_endpoint: self.meta.token,
            resource: self.meta.resource,
            access: t.access,
            refresh: t.refresh,
            expires: t.expires_in.map(|n| now() + n),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_save_never_writes_through_another_processs_temporary_file()
    -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let p = file(dir.path(), "remote");
        let other = p.with_extension("toml.tmp");
        std::fs::write(&other, "another process is writing this")?;
        let saved = Saved {
            endpoint: "https://x.test/mcp".into(),
            client_id: "cid".into(),
            client_secret: None,
            token_endpoint: "https://x.test/token".into(),
            resource: "https://x.test/mcp".into(),
            access: "at".into(),
            refresh: None,
            expires: None,
        };
        write(&p, &saved)?;
        assert_eq!(
            std::fs::read_to_string(&other)?,
            "another process is writing this"
        );
        assert!(read(&p, "https://x.test/mcp").is_some_and(|s| s.access == "at"));
        Ok(())
    }

    #[test]
    fn challenge_parameters_are_read_quoted_or_bare() {
        let c = r#"Bearer realm="mcp", resource_metadata="https://x.test/.well-known/oauth-protected-resource", scope="a b""#;
        assert_eq!(
            param(c, "resource_metadata").as_deref(),
            Some("https://x.test/.well-known/oauth-protected-resource")
        );
        assert_eq!(param(c, "scope").as_deref(), Some("a b"));
        assert_eq!(
            param("Bearer error=invalid_token, x=1", "error").as_deref(),
            Some("invalid_token")
        );
        assert_eq!(param(c, "missing"), None);
        assert_eq!(
            param(r#"Bearer xresource_metadata="no""#, "resource_metadata"),
            None
        );
    }
}
