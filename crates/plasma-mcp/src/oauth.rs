use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt;
use reqwest::Client;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use url::{Host, Url};

const SKEW: u64 = 60;
const STEP: Duration = Duration::from_secs(15);
const BODY_MAX: usize = 1024 * 1024;
const CALLBACK_MAX: usize = 16 * 1024;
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
    if let Err(e) = std::fs::rename(&tmp, p) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

struct Store {
    saved: Option<Saved>,
    /// True when `saved` holds newer tokens than disk because a write failed.
    dirty: bool,
}

fn webpki_tls_config() -> rustls::ClientConfig {
    static CONFIG: std::sync::OnceLock<rustls::ClientConfig> = std::sync::OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let _ = rustls::crypto::ring::default_provider().install_default();
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth()
        })
        .clone()
}

fn oauth_client() -> Result<Client, String> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let base = || {
        Client::builder()
            .connect_timeout(STEP)
            .redirect(reqwest::redirect::Policy::none())
    };
    #[cfg(target_os = "android")]
    {
        return base()
            .tls_backend_preconfigured(webpki_tls_config())
            .build()
            .map_err(|e| format!("cannot build OAuth HTTP client: {e}"));
    }
    #[cfg(not(target_os = "android"))]
    {
        match base().build() {
            Ok(client) => Ok(client),
            Err(_) => base()
                .tls_backend_preconfigured(webpki_tls_config())
                .build()
                .map_err(|e| format!("cannot build OAuth HTTP client: {e}")),
        }
    }
}

/// One server's login: the tokens on disk, refreshed one caller at a time so
/// a rotating refresh token is never spent twice.
pub(crate) struct Auth {
    path: PathBuf,
    endpoint: String,
    http: Result<Client, String>,
    store: Mutex<Store>,
    gate: tokio::sync::Mutex<()>,
}

impl Auth {
    pub(crate) fn open(dir: &Path, name: &str, endpoint: &str) -> Self {
        let path = file(dir, name);
        Self {
            store: Mutex::new(Store {
                saved: read(&path, endpoint),
                dirty: false,
            }),
            path,
            endpoint: endpoint.to_owned(),
            http: oauth_client(),
            gate: tokio::sync::Mutex::new(()),
        }
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn token(&self) -> Option<String> {
        self.store().saved.as_ref().map(|s| s.access.clone())
    }

    pub(crate) fn expiring(&self) -> bool {
        self.store()
            .saved
            .as_ref()
            .filter(|s| s.refresh.is_some())
            .and_then(|s| s.expires)
            .is_some_and(|e| e <= now() + SKEW)
    }

    fn install(&self, s: Saved) -> std::io::Result<()> {
        let res = write(&self.path, &s);
        let mut store = self.store();
        store.saved = Some(s);
        store.dirty = res.is_err();
        res
    }

    pub(crate) fn forget(&self) {
        let _ = std::fs::remove_file(&self.path);
        let mut store = self.store();
        store.saved = None;
        store.dirty = false;
    }

    /// Replaces `stale`, the access token a request was refused with. When the
    /// file already holds a newer one, another caller or process got there
    /// first and nothing is spent. A transient failure keeps the login.
    pub(crate) async fn refresh(&self, stale: &str) -> Refresh {
        let _turn = self.gate.lock().await;
        let cur = {
            let mut store = self.store();
            if store.dirty {
                let Some(s) = store.saved.clone() else {
                    store.dirty = false;
                    return Refresh::Gone;
                };
                s
            } else {
                let Some(disk) = read(&self.path, &self.endpoint) else {
                    store.saved = None;
                    return Refresh::Gone;
                };
                disk
            }
        };
        if cur.access != stale {
            let mut store = self.store();
            store.saved = Some(cur);
            return Refresh::Ok;
        }
        let Some(rt) = cur.refresh.clone() else {
            self.forget();
            return Refresh::Gone;
        };
        let allow_loopback = Url::parse(&self.endpoint).is_ok_and(|u| is_loopback(&u));
        if let Err(why) = validate_url(&cur.token_endpoint, allow_loopback) {
            return Refresh::Transient(why);
        }
        let http = match &self.http {
            Ok(c) => c,
            Err(why) => return Refresh::Transient(why.clone()),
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
        match token_request(http, &cur.token_endpoint, &form).await {
            Ok(t) => {
                let next = Saved {
                    access: t.access,
                    refresh: t.refresh.or(Some(rt)),
                    expires: t.expires_in.map(|n| now() + n),
                    ..cur
                };
                if let Err(e) = self.install(next) {
                    return Refresh::Transient(format!("cannot save refreshed token: {e}"));
                }
                Refresh::Ok
            }
            Err(Failed::Rejected(_)) => {
                // Another process may have spent the refresh token first and
                // saved the new ones, unless we know our own disk copy is stale.
                let dirty = self.store().dirty;
                let newer = (!dirty)
                    .then(|| read(&self.path, &self.endpoint))
                    .flatten()
                    .filter(|n| n.access != cur.access);
                match newer {
                    Some(n) => {
                        let mut store = self.store();
                        store.saved = Some(n);
                        store.dirty = false;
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

async fn read_body(res: reqwest::Response, max: usize) -> Result<Vec<u8>, String> {
    let mut body = res.bytes_stream();
    let mut buf = Vec::new();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        if buf.len().saturating_add(chunk.len()) > max {
            return Err("the response body is too large".into());
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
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
    if status.is_server_error() || matches!(status.as_u16(), 408 | 429) {
        return Err(Failed::Transient(format!("HTTP {}", status.as_u16())));
    }
    let bytes = read_body(res, BODY_MAX).await;
    if !status.is_success() {
        let body: Value = bytes
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or(Value::Null);
        let why = body["error_description"]
            .as_str()
            .or_else(|| body["error"].as_str())
            .unwrap_or("the token request was refused");
        return Err(Failed::Rejected(format!("HTTP {}: {why}", status.as_u16())));
    }
    let bytes = bytes.map_err(Failed::Transient)?;
    let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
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

/// The value of `key` in a `WWW-Authenticate` challenge (case-insensitive key,
/// quote-aware value parsing).
pub(crate) fn param(challenge: &str, key: &str) -> Option<String> {
    let bytes = challenge.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t' | b',') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && !matches!(bytes[i], b'=' | b' ' | b'\t' | b',') {
            i += 1;
        }
        let name = &challenge[start..i];
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
            i += 1;
        }
        let value = if i < bytes.len() && bytes[i] == b'"' {
            i += 1;
            let mut v = String::new();
            while i < bytes.len() {
                if bytes[i] == b'\\' && i + 1 < bytes.len() {
                    i += 1;
                    let rest = &challenge[i..];
                    if let Some(ch) = rest.chars().next() {
                        v.push(ch);
                        i += ch.len_utf8();
                    }
                } else if bytes[i] == b'"' {
                    i += 1;
                    break;
                } else if let Some(ch) = challenge[i..].chars().next() {
                    v.push(ch);
                    i += ch.len_utf8();
                } else {
                    break;
                }
            }
            v
        } else {
            let vstart = i;
            while i < bytes.len() && !matches!(bytes[i], b',' | b' ' | b'\t') {
                i += 1;
            }
            challenge[vstart..i].to_owned()
        };
        if name.eq_ignore_ascii_case(key) {
            return Some(value);
        }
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
    let bytes = read_body(res, BODY_MAX).await.ok()?;
    serde_json::from_slice(&bytes).ok()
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

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Domain(d) => {
            let d = d.trim_end_matches('.');
            d.eq_ignore_ascii_case("localhost") || d.to_ascii_lowercase().ends_with(".localhost")
        }
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

fn is_loopback(url: &Url) -> bool {
    url.host().is_some_and(|h| is_loopback_host(&h))
}

fn is_disallowed_v4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || ip.is_documentation()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || o[0] >= 240
}

fn is_disallowed_v6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_disallowed_v4(v4);
    }
    let s = ip.segments();
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x2001 && (s[1] == 0x0db8 || s[1] == 0x0000))
        || s[0] == 0x2002
        || (s[0] == 0x0064
            && s[1] == 0xff9b
            && (s[2] == 0x0001 || (s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0)))
        || (s[0] == 0 && s[1] == 0 && s[2] == 0 && s[3] == 0 && s[4] == 0 && s[5] == 0)
}

fn is_metadata_domain(domain: &str) -> bool {
    let d = domain.trim_end_matches('.').to_ascii_lowercase();
    matches!(
        d.as_str(),
        "metadata.google.internal" | "metadata.goog" | "instance-data"
    )
}

/// Validates an OAuth endpoint URL. Loopback `http://` targets are only
/// permitted when the configured MCP server itself is on loopback; all other
/// endpoints must use `https://` and must not target loopback, private,
/// link-local or cloud metadata addresses.
fn validate_url(raw: &str, allow_loopback: bool) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|e| format!("{raw}: {e}"))?;
    let Some(host) = url.host() else {
        return Err(format!("{raw} has no host"));
    };
    let target_loopback = is_loopback_host(&host);
    if allow_loopback && target_loopback {
        if !matches!(url.scheme(), "http" | "https") {
            return Err(format!("{raw} is not an http(s) URL"));
        }
        return Ok(url);
    }
    if url.scheme() != "https" {
        return Err(format!("{raw} must use https"));
    }
    if target_loopback {
        return Err(format!("{raw} targets a loopback address"));
    }
    match host {
        Host::Ipv4(ip) if is_disallowed_v4(ip) => {
            return Err(format!("{raw} targets a disallowed IP address"));
        }
        Host::Ipv6(ip) if is_disallowed_v6(ip) => {
            return Err(format!("{raw} targets a disallowed IP address"));
        }
        Host::Domain(d) if is_metadata_domain(d) => {
            return Err(format!("{raw} targets a metadata host"));
        }
        _ => {}
    }
    Ok(url)
}

/// RFC 9728 §3.1: `resource_metadata` must satisfy the URL guard and match the
/// protected resource's origin.
fn validate_resource_metadata(
    raw: &str,
    server: &Url,
    allow_loopback: bool,
) -> Result<Url, String> {
    let url = validate_url(raw, allow_loopback)?;
    if url.origin() != server.origin() {
        return Err(format!(
            "resource_metadata {raw} does not match server origin {}",
            server.origin().ascii_serialization()
        ));
    }
    Ok(url)
}

/// Protected-resource metadata (RFC 9728), then the authorization server's
/// (RFC 8414, or OpenID configuration).
async fn discover(http: &Client, server: &str, challenge: &str) -> Result<Meta, String> {
    let su = Url::parse(server).map_err(|e| e.to_string())?;
    let allow_loopback = is_loopback(&su);
    validate_url(server, allow_loopback)?;
    let origin = su.origin().ascii_serialization();
    let path = trimmed(su.path()).to_owned();
    let mut guesses = Vec::new();
    if let Some(rm) = param(challenge, "resource_metadata") {
        let rm = validate_resource_metadata(&rm, &su, allow_loopback)?;
        guesses.push(rm.into());
    }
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
    let iu = validate_url(&issuer, allow_loopback)?;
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
    let returned_issuer = m["issuer"]
        .as_str()
        .ok_or("the authorization server metadata has no issuer")?;
    if returned_issuer != issuer {
        return Err(format!(
            "authorization server issuer mismatch: expected {issuer}, got {returned_issuer}"
        ));
    }
    let field = |k: &str| m[k].as_str().map(str::to_owned);
    let authorize = field("authorization_endpoint")
        .ok_or("the authorization server has no authorization_endpoint")?;
    validate_url(&authorize, allow_loopback)?;
    let token = field("token_endpoint").ok_or("the authorization server has no token_endpoint")?;
    validate_url(&token, allow_loopback)?;
    let register = field("registration_endpoint");
    if let Some(reg) = &register {
        validate_url(reg, allow_loopback)?;
    }
    if let Some(methods) = m["code_challenge_methods_supported"].as_array()
        && !methods.iter().any(|x| x == "S256")
    {
        return Err("the authorization server does not support PKCE S256".into());
    }
    Ok(Meta {
        authorize,
        token,
        register,
        scope: param(challenge, "scope"),
        resource: found
            .as_ref()
            .and_then(|v| v["resource"].as_str())
            .map_or_else(|| server.to_owned(), str::to_owned),
    })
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
    let bytes = read_body(res, BODY_MAX)
        .await
        .map_err(|e| format!("client registration failed: {e}"))?;
    let v: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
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
    http: Client,
    listener: TcpListener,
    meta: Meta,
    client_id: String,
    secret: Option<String>,
    redirect: String,
    verifier: String,
    state: String,
}

/// Binds the loopback port, registers a client and builds the URL to open.
pub(crate) async fn begin(server: &str, challenge: &str) -> Result<(String, Flow), String> {
    let http = oauth_client()?;
    let meta = discover(&http, server, challenge).await?;
    let allow_loopback = Url::parse(server).is_ok_and(|u| is_loopback(&u));
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("cannot listen for the login callback: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let redirect = format!("http://127.0.0.1:{port}/callback");
    let registration = meta
        .register
        .as_deref()
        .ok_or("the server offers no dynamic client registration, which plasma needs")?;
    validate_url(&meta.token, allow_loopback)?;
    let reg_url = validate_url(registration, allow_loopback)?;
    let (client_id, secret) = register(&http, reg_url.as_str(), &redirect).await?;
    let verifier = URL_SAFE_NO_PAD.encode(random::<48>()?);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(random::<24>()?);
    let mut url = validate_url(&meta.authorize, allow_loopback)?;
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
        http,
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

async fn read_request_line<R: AsyncRead + Unpin>(sock: &mut R) -> Option<String> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let read = async {
        loop {
            let n = sock.read(&mut chunk).await.ok()?;
            if n == 0 {
                break;
            }
            let take = (CALLBACK_MAX - buf.len()).min(n);
            buf.extend_from_slice(&chunk[..take]);
            if buf.windows(2).any(|w| w == b"\r\n") || buf.len() >= CALLBACK_MAX {
                break;
            }
        }
        Some(())
    };
    tokio::time::timeout(REQUEST_WAIT, read).await.ok()??;
    if buf.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

impl Flow {
    async fn callback(&self) -> Result<String, String> {
        loop {
            let (mut sock, _) = self.listener.accept().await.map_err(|e| e.to_string())?;
            let Some(head) = read_request_line(&mut sock).await else {
                continue;
            };
            if head.len() >= CALLBACK_MAX && !head.contains("\r\n") {
                answer(&mut sock, "400 Bad Request", "Bad request.").await;
                continue;
            }
            let first_line = head.split("\r\n").next().unwrap_or(&head);
            let target = first_line.split_whitespace().nth(1).unwrap_or("/");
            let Some(url) = Url::parse("http://127.0.0.1")
                .ok()
                .and_then(|base| base.join(target).ok())
                .filter(is_loopback)
            else {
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
            if q("state").as_deref() != Some(self.state.as_str()) {
                answer(
                    &mut sock,
                    "400 Bad Request",
                    "Login failed. Return to Plasma.",
                )
                .await;
                continue;
            }
            if let Some(e) = q("error") {
                answer(
                    &mut sock,
                    "400 Bad Request",
                    "Login failed. Return to Plasma.",
                )
                .await;
                return Err(q("error_description").unwrap_or(e));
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
    pub(crate) async fn finish(self, auth: &Auth) -> Result<(), String> {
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
        let t = token_request(&self.http, &self.meta.token, &pairs)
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
        })
        .map_err(|e| format!("cannot save login: {e}"))?;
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

    type TestResult<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

    async fn spawn_http_once(
        response: Vec<u8>,
    ) -> TestResult<(String, tokio::task::JoinHandle<()>)> {
        let ln = TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", ln.local_addr()?);
        let task = tokio::spawn(async move {
            if let Ok((mut sock, _)) = ln.accept().await {
                let mut req = [0u8; 4096];
                let _ = sock.read(&mut req).await;
                let _ = sock.write_all(&response).await;
                let _ = sock.shutdown().await;
            }
        });
        Ok((base, task))
    }

    #[test]
    fn url_validation_blocks_ssrf_plaintext_and_cross_origin_metadata() -> TestResult {
        let remote = Url::parse("https://mcp.example.com/v1/mcp")?;
        assert!(
            validate_resource_metadata(
                "https://mcp.example.com/.well-known/oauth-protected-resource",
                &remote,
                false
            )
            .is_ok()
        );
        for bad in [
            "http://mcp.example.com/.well-known/oauth-protected-resource",
            "https://evil.example.com/.well-known/oauth-protected-resource",
            "https://mcp.example.com:8443/.well-known/oauth-protected-resource",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/latest/meta-data/",
        ] {
            assert!(
                validate_resource_metadata(bad, &remote, false).is_err(),
                "expected resource_metadata {bad} to fail"
            );
        }

        assert!(validate_url("https://auth.example.com/oauth", false).is_ok());
        for bad in [
            "http://auth.example.com/token",
            "javascript:alert(1)",
            "https://127.0.0.1/token",
            "https://localhost/token",
            "https://sub.localhost/token",
            "https://[::1]/token",
            "https://[::ffff:127.0.0.1]/token",
            "https://10.0.0.1/token",
            "https://172.16.0.1/token",
            "https://192.168.1.1/token",
            "https://169.254.169.254/latest/meta-data/",
            "https://[::ffff:169.254.169.254]/",
            "https://100.100.100.200/",
            "https://[fc00::1]/token",
            "https://[fe80::1]/token",
            "https://metadata.google.internal/computeMetadata/v1/",
        ] {
            assert!(
                validate_url(bad, false).is_err(),
                "expected remote URL {bad} to fail"
            );
        }

        let local = Url::parse("http://127.0.0.1:8080/mcp")?;
        assert!(
            validate_resource_metadata(
                "http://127.0.0.1:8080/.well-known/oauth-protected-resource",
                &local,
                true
            )
            .is_ok()
        );
        assert!(
            validate_resource_metadata(
                "http://127.0.0.1:9090/.well-known/oauth-protected-resource",
                &local,
                true
            )
            .is_err()
        );
        assert!(validate_url("http://127.0.0.1:9090/token", true).is_ok());
        assert!(validate_url("http://localhost:9090/token", true).is_ok());
        assert!(validate_url("http://169.254.169.254/latest/meta-data/", true).is_err());
        assert!(validate_url("https://169.254.169.254/latest/meta-data/", true).is_err());
        Ok(())
    }

    #[tokio::test]
    async fn discover_verifies_issuer_and_blocks_cross_origin_metadata_and_redirects() -> TestResult
    {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = oauth_client()?;

        let trap = TcpListener::bind("127.0.0.1:0").await?;
        let trap_addr = trap.local_addr()?;
        let trap_hit = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let trap_flag = std::sync::Arc::clone(&trap_hit);
        let trap_task = tokio::spawn(async move {
            if trap.accept().await.is_ok() {
                trap_flag.store(true, Ordering::Release);
            }
        });

        // Cross-origin resource_metadata is rejected before any HTTP request is made.
        let challenge = format!(
            r#"Bearer resource_metadata="http://{trap_addr}/.well-known/oauth-protected-resource""#
        );
        let err = discover(&http, "http://127.0.0.1:1/mcp", &challenge)
            .await
            .err()
            .ok_or("cross-origin resource_metadata succeeded")?;
        assert!(err.contains("does not match server origin"), "{err}");
        assert!(!trap_hit.load(Ordering::Acquire));

        // 302 redirect on metadata/registration/token must never be followed.
        let redir = format!(
            "HTTP/1.1 302 Found\r\nlocation: http://{trap_addr}/steal\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
        let (redir_base, t1) = spawn_http_once(redir.as_bytes().to_vec()).await?;
        assert!(
            get_json(&http, &format!("{redir_base}/meta"))
                .await
                .is_none()
        );
        let _ = t1.await;
        let (redir_base, t2) = spawn_http_once(redir.as_bytes().to_vec()).await?;
        assert!(
            register(&http, &format!("{redir_base}/reg"), "http://127.0.0.1:1/cb")
                .await
                .is_err()
        );
        let _ = t2.await;
        let (redir_base, t3) = spawn_http_once(redir.as_bytes().to_vec()).await?;
        assert!(
            token_request(&http, &format!("{redir_base}/tok"), &[])
                .await
                .is_err()
        );
        let _ = t3.await;
        assert!(!trap_hit.load(Ordering::Acquire));
        trap_task.abort();

        // RFC 8414 §3.3: mismatched `issuer` in authorization server metadata is rejected.
        let ln = TcpListener::bind("127.0.0.1:0").await?;
        let base = format!("http://{}", ln.local_addr()?);
        let base_srv = base.clone();
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut sock, _)) = ln.accept().await else {
                    break;
                };
                let mut req = [0u8; 4096];
                let Ok(n) = sock.read(&mut req).await else {
                    break;
                };
                let head = String::from_utf8_lossy(&req[..n]);
                let body = if head.contains("oauth-protected-resource") {
                    json!({ "resource": format!("{base_srv}/mcp"), "authorization_servers": [base_srv] })
                        .to_string()
                } else {
                    json!({
                        "issuer": "http://127.0.0.1:9999",
                        "authorization_endpoint": format!("{base_srv}/authorize"),
                        "token_endpoint": format!("{base_srv}/token"),
                        "registration_endpoint": format!("{base_srv}/register"),
                    })
                    .to_string()
                };
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(res.as_bytes()).await;
            }
        });
        let err = discover(&http, &format!("{base}/mcp"), "")
            .await
            .err()
            .ok_or("mismatched issuer succeeded")?;
        assert!(err.contains("issuer mismatch"), "{err}");
        srv.abort();
        Ok(())
    }

    #[tokio::test]
    async fn oauth_endpoints_cap_response_body_size() -> TestResult {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let http = oauth_client()?;
        let big = format!(r#"{{"access_token":"{}"}}"#, "a".repeat(BODY_MAX + 64));
        let res = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{big}",
            big.len()
        )
        .into_bytes();

        let (base, t1) = spawn_http_once(res.clone()).await?;
        assert!(get_json(&http, &format!("{base}/meta")).await.is_none());
        let _ = t1.await;

        let (base, t2) = spawn_http_once(res.clone()).await?;
        let err = register(&http, &format!("{base}/reg"), "http://127.0.0.1:1/cb")
            .await
            .err()
            .ok_or("oversized register succeeded")?;
        assert!(err.contains("too large"), "{err}");
        let _ = t2.await;

        let (base, t3) = spawn_http_once(res).await?;
        let err = token_request(&http, &format!("{base}/tok"), &[])
            .await
            .err()
            .ok_or("oversized token_request succeeded")?;
        assert!(
            matches!(err, Failed::Transient(ref m) if m.contains("too large")),
            "unexpected error"
        );
        let _ = t3.await;
        Ok(())
    }

    #[test]
    fn expiring_requires_a_refresh_token() -> TestResult {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = tempfile::tempdir()?;
        let auth = Auth::open(dir.path(), "remote", "https://x.test/mcp");
        let base = Saved {
            endpoint: "https://x.test/mcp".into(),
            client_id: "cid".into(),
            client_secret: None,
            token_endpoint: "https://x.test/token".into(),
            resource: "https://x.test/mcp".into(),
            access: "at".into(),
            refresh: None,
            expires: Some(now() + 10),
        };
        auth.install(base.clone())?;
        assert!(
            !auth.expiring(),
            "access token without a refresh token must not trigger proactive refresh"
        );
        auth.install(Saved {
            refresh: Some("rt".into()),
            ..base
        })?;
        assert!(auth.expiring());
        Ok(())
    }

    #[tokio::test]
    async fn install_write_error_is_reported_and_refresh_does_not_revert_to_stale_disk()
    -> TestResult {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let dir = tempfile::tempdir()?;
        let token_body = r#"{"access_token":"at3","refresh_token":"rt3","expires_in":3600}"#;
        let token_res = format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{token_body}",
            token_body.len()
        );
        let ln = TcpListener::bind("127.0.0.1:0").await?;
        let tok_base = format!("http://{}", ln.local_addr()?);
        let got_rt = std::sync::Arc::new(Mutex::new(String::new()));
        let got_rt_srv = std::sync::Arc::clone(&got_rt);
        let srv = tokio::spawn(async move {
            if let Ok((mut sock, _)) = ln.accept().await {
                let mut req = [0u8; 4096];
                if let Ok(n) = sock.read(&mut req).await {
                    *got_rt_srv.lock().unwrap_or_else(PoisonError::into_inner) =
                        String::from_utf8_lossy(&req[..n]).into_owned();
                }
                let _ = sock.write_all(token_res.as_bytes()).await;
                let _ = sock.shutdown().await;
            }
        });

        let endpoint = format!("{tok_base}/mcp");
        let auth = Auth::open(dir.path(), "remote", &endpoint);
        let p = file(dir.path(), "remote");
        // Make `p` a non-empty directory so atomic rename in `write()` fails on all platforms.
        std::fs::create_dir_all(p.join("blocker"))?;
        let s2 = Saved {
            endpoint: endpoint.clone(),
            client_id: "cid".into(),
            client_secret: None,
            token_endpoint: format!("{tok_base}/token"),
            resource: endpoint.clone(),
            access: "at2".into(),
            refresh: Some("rt2".into()),
            expires: Some(now() + 3600),
        };
        assert!(auth.install(s2.clone()).is_err());
        assert_eq!(auth.token().as_deref(), Some("at2"));

        // Replace blocker directory with stale disk tokens (`at1`/`rt1`).
        std::fs::remove_dir_all(&p)?;
        write(
            &p,
            &Saved {
                access: "at1".into(),
                refresh: Some("rt1".into()),
                ..s2
            },
        )?;

        // Refreshing `at2` must use in-memory `rt2` instead of reverting to stale disk `at1`.
        assert!(matches!(auth.refresh("at2").await, Refresh::Ok));
        let _ = srv.await;
        assert_eq!(auth.token().as_deref(), Some("at3"));
        assert!(
            got_rt
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains("refresh_token=rt2")
        );
        assert_eq!(
            read(&p, &endpoint).map(|s| s.access).as_deref(),
            Some("at3")
        );
        Ok(())
    }

    #[tokio::test]
    async fn loopback_callback_handles_split_writes_and_oversized_lines() -> TestResult {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let addr = listener.local_addr()?;
        let flow = Flow {
            http: oauth_client()?,
            listener,
            meta: Meta {
                authorize: "http://127.0.0.1/authorize".into(),
                token: "http://127.0.0.1/token".into(),
                register: None,
                scope: None,
                resource: "http://127.0.0.1/mcp".into(),
            },
            client_id: "cid".into(),
            secret: None,
            redirect: format!("http://{addr}/callback"),
            verifier: "v".into(),
            state: "st123".into(),
        };

        let client = tokio::spawn(async move {
            // First connection sends > 16 KiB without CRLF -> gets 400 and does not abort login.
            let mut bad = tokio::net::TcpStream::connect(addr).await?;
            let big = vec![b'a'; CALLBACK_MAX + 128];
            let _ = bad.write_all(&big).await;
            let _ = bad.shutdown().await;
            let mut reply = Vec::new();
            let _ = bad.read_to_end(&mut reply).await;
            assert!(String::from_utf8_lossy(&reply).starts_with("HTTP/1.1 400"));

            // Second connection sends the callback request line in small fragments.
            let mut ok = tokio::net::TcpStream::connect(addr).await?;
            for part in [
                "GET ",
                "/callback?code=split-code",
                "&state=st123 ",
                "HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            ] {
                ok.write_all(part.as_bytes()).await?;
                ok.flush().await?;
                tokio::time::sleep(Duration::from_millis(15)).await;
            }
            let mut reply = Vec::new();
            ok.read_to_end(&mut reply).await?;
            assert!(String::from_utf8_lossy(&reply).starts_with("HTTP/1.1 200"));
            TestResult::Ok(())
        });

        let code = flow.callback().await?;
        assert_eq!(code, "split-code");
        client.await??;
        Ok(())
    }
}
