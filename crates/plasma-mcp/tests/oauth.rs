use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use plasma_mcp::{CallError, OauthClient, ServerCfg, Servers, Transport};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot};
use tokio_util::sync::CancellationToken;

#[path = "support/common.rs"]
mod common;
#[path = "support/logic.rs"]
mod logic;

use common::{R, read_req, reply, until};

#[derive(Default)]
struct St {
    access: HashSet<String>,
    refresh: Option<String>,
    challenge: String,
    redirect: String,
    issued: u32,
    refreshes: u32,
    fail_next: Option<u16>,
    invalid_grant: bool,
    resource: Option<String>,
    bearers: Vec<String>,
    token_requests: Vec<HashMap<String, String>>,
    no_refresh: bool,
    expires_in: Option<u64>,
    readers: Option<mpsc::UnboundedSender<oneshot::Receiver<std::io::Result<usize>>>>,
    client: String,
    no_register: bool,
    registrations: Vec<Value>,
    supported: Vec<String>,
    challenge_scope: Option<String>,
    granted: String,
    needs: Option<String>,
    forbid: bool,
    sends_issuer: bool,
    callback: String,
}

struct Oauth {
    base: String,
    st: Arc<Mutex<St>>,
}

impl Oauth {
    fn st(&self) -> std::sync::MutexGuard<'_, St> {
        self.st
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn expire(&self) {
        self.st().access.clear();
    }
}

async fn send(sock: &mut TcpStream, status: &str, extra: &[(&str, &str)], body: &str) {
    let mut h = vec![("content-type", "application/json")];
    h.extend_from_slice(extra);
    reply(sock, status, &h, body).await;
}

fn form(body: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(body.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

async fn handle(base: &str, st: &Mutex<St>, mut sock: TcpStream) {
    let Some(r) = read_req(&mut sock).await else {
        return;
    };
    let path = r.path.split('?').next().unwrap_or("").to_owned();
    let auth = r
        .headers
        .get("authorization")
        .map_or("", |v| v.trim_start_matches("Bearer "))
        .to_owned();
    match (r.method.as_str(), path.as_str()) {
        ("GET", "/.well-known/oauth-protected-resource") => {
            let b = {
                let s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let resource = s.resource.clone().unwrap_or_else(|| format!("{base}/mcp"));
                json!({
                    "resource": resource,
                    "authorization_servers": [base],
                    "scopes_supported": s.supported,
                })
            };
            send(&mut sock, "200 OK", &[], &b.to_string()).await;
        }
        ("GET", "/.well-known/oauth-authorization-server") => {
            let b = {
                let s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                let mut b = json!({
                    "issuer": base,
                    "authorization_endpoint": format!("{base}/authorize"),
                    "token_endpoint": format!("{base}/token"),
                    "code_challenge_methods_supported": ["S256"],
                    "authorization_response_iss_parameter_supported": s.sends_issuer,
                });
                if !s.no_register {
                    b["registration_endpoint"] = json!(format!("{base}/register"));
                }
                b
            };
            send(&mut sock, "200 OK", &[], &b.to_string()).await;
        }
        ("POST", "/register") => {
            {
                let mut s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                s.redirect = r.body["redirect_uris"][0].as_str().unwrap_or("").to_owned();
                s.registrations.push(r.body);
            }
            send(&mut sock, "201 Created", &[], r#"{"client_id":"cid"}"#).await;
        }
        ("POST", "/token") => token(st, &r.raw, &mut sock).await,
        ("GET", "/mcp") => {
            let readers = st
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .readers
                .clone();
            let Some(readers) = readers else {
                send(&mut sock, "405 Method Not Allowed", &[], "{}").await;
                return;
            };
            let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n: ok\n\n";
            if sock.write_all(head.as_bytes()).await.is_err() {
                return;
            }
            let (tx, rx) = oneshot::channel();
            let _ = readers.send(rx);
            let mut byte = [0u8; 1];
            let _ = tx.send(sock.read(&mut byte).await);
        }
        ("POST", "/mcp") => mcp(base, st, &auth, &r.body, &mut sock).await,
        ("DELETE", "/mcp") => send(&mut sock, "200 OK", &[], "{}").await,
        _ => send(&mut sock, "405 Method Not Allowed", &[], "{}").await,
    }
}

async fn token(st: &Mutex<St>, body: &str, sock: &mut TcpStream) {
    let f = form(body);
    let grant = f.get("grant_type").map_or("", String::as_str);
    if grant == "refresh_token" {
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
    let out = {
        let mut s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.token_requests.push(f.clone());
        if grant == "refresh_token" {
            if let Some(code) = s.fail_next.take() {
                Err(code)
            } else if s.invalid_grant || f.get("refresh_token") != s.refresh.as_ref() {
                Err(400)
            } else {
                s.refreshes += 1;
                Ok(())
            }
        } else {
            let verifier = f.get("code_verifier").map_or("", String::as_str);
            let ok = f.get("code").map(String::as_str) == Some("the-code")
                && URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())) == s.challenge
                && f.get("redirect_uri") == Some(&s.redirect)
                && f.get("client_id") == Some(&s.client);
            if ok { Ok(()) } else { Err(400) }
        }
        .map(|()| {
            s.issued += 1;
            let at = format!("at{}", s.issued);
            let rt = (!s.no_refresh).then(|| format!("rt{}", s.issued));
            s.access.insert(at.clone());
            s.refresh = rt.clone();
            (at, rt, s.expires_in.unwrap_or(3600))
        })
    };
    match out {
        Ok((at, rt, expires_in)) => {
            let mut b = json!({ "access_token": at, "expires_in": expires_in });
            if let Some(rt) = rt {
                b["refresh_token"] = json!(rt);
            }
            send(sock, "200 OK", &[], &b.to_string()).await;
        }
        Err(400) => {
            if grant == "refresh_token" {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            send(sock, "400 Bad Request", &[], r#"{"error":"invalid_grant"}"#).await;
        }
        Err(c) => send(sock, &format!("{c} Error"), &[], "{}").await,
    }
}

async fn mcp(base: &str, st: &Mutex<St>, auth: &str, v: &Value, sock: &mut TcpStream) {
    let ok = {
        let mut s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        s.bearers.push(auth.to_owned());
        s.access.contains(auth)
    };
    let (scope, needs, forbid) = {
        let s = st.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let missing = |n: &String| !s.granted.split(' ').any(|g| g == n);
        (
            s.challenge_scope.clone(),
            s.needs.clone().filter(missing),
            s.forbid,
        )
    };
    if !ok {
        let mut h =
            format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\"");
        if let Some(scope) = scope {
            h.push_str(&format!(", scope=\"{scope}\""));
        }
        return send(sock, "401 Unauthorized", &[("www-authenticate", &h)], "{}").await;
    }
    if v["method"] == "tools/call" {
        if let Some(scope) = needs {
            let h = format!("Bearer error=\"insufficient_scope\", scope=\"{scope}\"");
            return send(sock, "403 Forbidden", &[("www-authenticate", &h)], "{}").await;
        }
        if forbid {
            let h = "Bearer error=\"access_denied\"";
            return send(sock, "403 Forbidden", &[("www-authenticate", h)], "{}").await;
        }
    }
    match logic::handle(&mut logic::Scenario::default(), v)
        .send
        .first()
    {
        Some(r) => send(sock, "200 OK", &[], &r.to_string()).await,
        None => send(sock, "202 Accepted", &[], "").await,
    }
}

async fn serve() -> R<Oauth> {
    let l = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", l.local_addr()?);
    let st = Arc::new(Mutex::new(St {
        client: "cid".into(),
        ..St::default()
    }));
    let (b, s) = (base.clone(), Arc::clone(&st));
    tokio::spawn(async move {
        while let Ok((sock, _)) = l.accept().await {
            let (b, s) = (b.clone(), Arc::clone(&s));
            tokio::spawn(async move { handle(&b, &s, sock).await });
        }
    });
    Ok(Oauth { base, st })
}

fn cfg(o: &Oauth) -> ServerCfg {
    ServerCfg {
        name: "remote".into(),
        transport: Transport::Http {
            url: format!("{}/mcp", o.base),
            headers: Vec::new(),
            oauth: None,
        },
        tools: None,
        timeout: Duration::from_secs(20),
        instructions: false,
    }
}

async fn start(o: &Oauth, dir: &std::path::Path) -> R<Servers> {
    start_cfg(cfg(o), dir).await
}

async fn start_client(o: &Oauth, dir: &std::path::Path, client: OauthClient) -> R<Servers> {
    o.st().client = client.client_id.clone();
    let mut cfg = cfg(o);
    if let Transport::Http { oauth, .. } = &mut cfg.transport {
        *oauth = Some(client);
    }
    start_cfg(cfg, dir).await
}

async fn start_cfg(cfg: ServerCfg, dir: &std::path::Path) -> R<Servers> {
    let s = Servers::start_with(
        vec![cfg],
        &plasma_provider::http_client()?,
        std::env::temp_dir(),
        Some(dir.to_owned()),
    );
    s.settled(Duration::from_secs(20)).await;
    Ok(s)
}

fn query(url: &str) -> R<HashMap<String, String>> {
    Ok(form(url::Url::parse(url)?.query().unwrap_or("")))
}

async fn browse(o: &Oauth, url: &str) -> R {
    assert!(visit(o, url).await?.is_success());
    Ok(())
}

async fn visit(o: &Oauth, url: &str) -> R<reqwest::StatusCode> {
    let q = query(url)?;
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(
        q["resource"],
        o.st()
            .resource
            .clone()
            .unwrap_or_else(|| format!("{}/mcp", o.base))
    );
    let back = {
        let mut s = o.st();
        assert_eq!(q["client_id"], s.client);
        s.challenge = q["code_challenge"].clone();
        s.granted = q.get("scope").cloned().unwrap_or_default();
        if s.registrations.is_empty() {
            s.redirect = q["redirect_uri"].clone();
        }
        format!(
            "{}?code=the-code&state={}{}",
            q["redirect_uri"], q["state"], s.callback
        )
    };
    let res = plasma_provider::http_client()?.get(back).send().await?;
    Ok(res.status())
}

async fn login(o: &Oauth, s: &Servers) -> R {
    let url = s.login("remote").await?;
    browse(o, &url).await?;
    until("the server to connect", || s.status()[0].state == "ready").await
}

async fn echo(s: &Servers, text: &str) -> Result<String, CallError> {
    s.call(
        "mcp__remote__echo",
        json!({ "text": text }),
        &CancellationToken::new(),
    )
    .await
}

fn file(dir: &std::path::Path) -> std::path::PathBuf {
    dir.join("mcp-oauth-remote.toml")
}

fn saved(dir: &std::path::Path) -> Value {
    std::fs::read_to_string(file(dir))
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

#[tokio::test]
async fn a_401_needs_a_login_and_the_saved_login_outlives_the_process_until_logout() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    assert_eq!(s.status()[0].state, "needs_auth");
    assert!(s.tools().is_empty());
    login(&o, &s).await?;
    assert_eq!(echo(&s, "hi").await?, "echo:hi");
    assert_eq!(saved(dir.path())["refresh"], "rt1");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(file(dir.path()))?.permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    drop(s);
    let s = start(&o, dir.path()).await?;
    assert_eq!(s.status()[0].state, "ready");
    assert_eq!(echo(&s, "x").await?, "echo:x");
    assert!(s.logout("remote").await);
    assert!(!file(dir.path()).exists());
    until("needs_auth", || s.status()[0].state == "needs_auth").await?;
    assert!(!s.logout("nope").await);
    Ok(())
}

#[tokio::test]
async fn a_browser_login_reports_each_change_until_the_server_is_ready() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    let (tx, mut changes) = mpsc::unbounded_channel();
    s.on_change(move || {
        let _ = tx.send(());
    });
    let url = s.login("remote").await?;
    browse(&o, &url).await?;
    tokio::time::timeout(Duration::from_secs(20), async {
        while s.status()[0].state != "ready" {
            changes.recv().await.ok_or("the hook was dropped")?;
        }
        R::Ok(())
    })
    .await?
}

#[tokio::test]
async fn a_silent_connection_to_the_login_redirect_does_not_block_the_login() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    let url = s.login("remote").await?;
    let redirect = url::Url::parse(&url)?
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .map(|(_, v)| v.into_owned())
        .ok_or("no redirect_uri")?;
    let port = url::Url::parse(&redirect)?.port().ok_or("no port")?;
    let _silent = TcpStream::connect(("127.0.0.1", port)).await?;
    tokio::time::timeout(Duration::from_secs(20), browse(&o, &url))
        .await
        .map_err(|_| "the redirect was not answered")??;
    until("the server to connect", || s.status()[0].state == "ready").await?;
    assert_eq!(echo(&s, "hi").await?, "echo:hi");
    Ok(())
}

#[tokio::test]
async fn a_callback_with_the_wrong_state_does_not_abort_the_login() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    let url = s.login("remote").await?;
    let redirect = url::Url::parse(&url)?
        .query_pairs()
        .find(|(k, _)| k == "redirect_uri")
        .map(|(_, v)| v.into_owned())
        .ok_or("no redirect_uri")?;
    let http = plasma_provider::http_client()?;
    for q in ["error=access_denied&state=forged", "code=x&state=forged"] {
        let res = http.get(format!("{redirect}?{q}")).send().await?;
        assert_eq!(res.status().as_u16(), 400);
    }
    browse(&o, &url).await?;
    until("the server to connect", || s.status()[0].state == "ready").await?;
    assert_eq!(echo(&s, "hi").await?, "echo:hi");
    Ok(())
}

#[tokio::test]
async fn a_saved_login_is_not_sent_to_a_new_endpoint_with_the_same_name() -> R {
    for reload in [false, true] {
        let a = serve().await?;
        let b = serve().await?;
        let dir = tempfile::tempdir()?;
        let s = start(&a, dir.path()).await?;
        login(&a, &s).await?;
        let mut credentials = saved(dir.path());
        credentials["client_secret"] = json!("canary-a-secret");
        std::fs::write(file(dir.path()), toml::to_string(&credentials)?)?;
        assert_eq!(credentials["endpoint"], format!("{}/mcp", a.base));

        let s = if reload {
            s.apply(vec![cfg(&b)]).await;
            s.settled(Duration::from_secs(20)).await;
            s
        } else {
            drop(s);
            start(&b, dir.path()).await?
        };
        assert_eq!(s.status()[0].state, "needs_auth");
        assert!(s.tools().is_empty());
        assert!(b.st().bearers.iter().all(String::is_empty));
        assert!(b.st().token_requests.is_empty());
        assert_eq!(a.st().token_requests.len(), 1);
        assert_eq!(saved(dir.path()), credentials);
        login(&b, &s).await?;
        assert_eq!(echo(&s, "new endpoint").await?, "echo:new endpoint");
        assert_eq!(saved(dir.path())["endpoint"], format!("{}/mcp", b.base));
    }
    Ok(())
}

#[tokio::test]
async fn refresh_does_not_import_another_endpoints_credentials_from_disk() -> R {
    for same_access in [false, true] {
        let a = serve().await?;
        let b = serve().await?;
        b.st().issued = 100;
        let dir_a = tempfile::tempdir()?;
        let dir_b = tempfile::tempdir()?;
        let s = start(&a, dir_a.path()).await?;
        login(&a, &s).await?;
        let other = start(&b, dir_b.path()).await?;
        login(&b, &other).await?;
        drop(other);
        let mut credentials = saved(dir_b.path());
        credentials["client_secret"] = json!("canary-b-secret");
        if same_access {
            credentials["access"] = saved(dir_a.path())["access"].clone();
        }
        std::fs::write(file(dir_a.path()), toml::to_string(&credentials)?)?;
        a.st().bearers.clear();
        a.st().token_requests.clear();
        b.st().bearers.clear();
        b.st().token_requests.clear();
        a.expire();

        let err = echo(&s, "refused").await.err().ok_or("call succeeded")?;
        assert!(err.to_string().contains("plasma mcp login remote"));
        assert_eq!(s.status()[0].state, "needs_auth");
        assert!(s.tools().is_empty());
        assert!(a.st().bearers.iter().all(|v| v == "at1"));
        assert!(a.st().token_requests.is_empty());
        assert!(b.st().bearers.is_empty());
        assert!(b.st().token_requests.is_empty());
        assert_eq!(saved(dir_a.path()), credentials);
        login(&a, &s).await?;
        assert_eq!(echo(&s, "recovered").await?, "echo:recovered");
    }
    Ok(())
}

#[tokio::test]
async fn legacy_logins_and_changed_paths_or_queries_require_login() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    drop(s);
    let credentials = saved(dir.path());
    for endpoint in [
        None,
        Some(format!("{}/mcp/other", o.base)),
        Some(format!("{}/mcp?account=other", o.base)),
    ] {
        let mut changed = credentials.clone();
        match endpoint {
            Some(endpoint) => changed["endpoint"] = json!(endpoint),
            None => {
                changed
                    .as_object_mut()
                    .ok_or("not a table")?
                    .remove("endpoint");
            }
        }
        std::fs::write(file(dir.path()), toml::to_string(&changed)?)?;
        o.st().bearers.clear();
        o.st().token_requests.clear();
        let s = start(&o, dir.path()).await?;
        assert_eq!(s.status()[0].state, "needs_auth");
        assert!(o.st().bearers.iter().all(String::is_empty));
        assert!(o.st().token_requests.is_empty());
        assert_eq!(saved(dir.path()), changed);
    }
    Ok(())
}

#[tokio::test]
async fn a_canonical_resource_can_differ_from_the_endpoint() -> R {
    let o = serve().await?;
    let resource = format!("{}/", o.base);
    o.st().resource = Some(resource.clone());
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    assert_eq!(saved(dir.path())["resource"], resource);
    assert_eq!(saved(dir.path())["endpoint"], format!("{}/mcp", o.base));
    drop(s);
    let s = start(&o, dir.path()).await?;
    assert_eq!(echo(&s, "loaded").await?, "echo:loaded");
    o.expire();
    assert_eq!(echo(&s, "refreshed").await?, "echo:refreshed");
    assert_eq!(o.st().refreshes, 1);
    assert!(
        o.st()
            .token_requests
            .iter()
            .all(|f| f["resource"] == resource)
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_refused_calls_share_one_refresh_and_save_the_rotated_token() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    o.expire();
    let sr = &s;
    let all = futures_util::future::join_all(
        (0..6).map(|i| async move { echo(sr, &i.to_string()).await }),
    )
    .await;
    for (i, r) in all.into_iter().enumerate() {
        assert_eq!(r?, format!("echo:{i}"));
    }
    assert_eq!(saved(dir.path())["refresh"], "rt2");
    assert_eq!(echo(&s, "b").await?, "echo:b");
    assert_eq!(o.st().refreshes, 1);
    Ok(())
}

#[tokio::test]
async fn a_refresh_that_loses_to_another_process_adopts_the_winners_tokens() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let first = start(&o, dir.path()).await?;
    login(&o, &first).await?;
    let second = start(&o, dir.path()).await?;
    assert_eq!(second.status()[0].state, "ready");
    o.expire();
    let (a, b) = tokio::join!(echo(&first, "a"), echo(&second, "b"));
    assert_eq!(a?, "echo:a");
    assert_eq!(b?, "echo:b");
    assert_eq!(o.st().refreshes, 1);
    assert_eq!(saved(dir.path())["refresh"], "rt2");
    for s in [&first, &second] {
        assert_eq!(s.status()[0].state, "ready");
    }
    assert_eq!(echo(&second, "c").await?, "echo:c");
    Ok(())
}

#[tokio::test]
async fn a_transient_refresh_failure_keeps_the_login_and_a_rejected_one_drops_it() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    o.expire();
    o.st().fail_next = Some(503);
    let err = echo(&s, "a").await.err().map(|e| e.to_string());
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("could not be refreshed")),
        "{err:?}"
    );
    assert_eq!(s.status()[0].state, "ready");
    assert_eq!(saved(dir.path())["refresh"], "rt1");
    assert_eq!(echo(&s, "b").await?, "echo:b");
    assert_eq!(saved(dir.path())["refresh"], "rt2");
    o.expire();
    o.st().invalid_grant = true;
    let err = echo(&s, "c").await.err().map(|e| e.to_string());
    assert!(
        err.as_deref()
            .is_some_and(|e| e.contains("plasma mcp login remote")),
        "{err:?}"
    );
    assert_eq!(s.status()[0].state, "needs_auth");
    assert!(s.tools().is_empty());
    assert!(!file(dir.path()).exists());
    Ok(())
}

#[tokio::test]
async fn an_expiring_access_token_without_refresh_token_is_not_wiped_proactively() -> R {
    let o = serve().await?;
    {
        let mut st = o.st();
        st.no_refresh = true;
        st.expires_in = Some(30);
    }
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    assert_eq!(echo(&s, "still-valid").await?, "echo:still-valid");
    assert_eq!(o.st().token_requests.len(), 1);
    assert_eq!(saved(dir.path())["access"], "at1");
    Ok(())
}

#[tokio::test]
async fn relogin_closes_the_previous_http_reader_and_replaces_the_connection() -> R {
    let o = serve().await?;
    let (readers, mut rx) = mpsc::unbounded_channel();
    o.st().readers = Some(readers);
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    let first_reader = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await?
        .ok_or("missing first GET reader")?;

    login(&o, &s).await?;
    match tokio::time::timeout(Duration::from_secs(2), first_reader).await?? {
        Ok(bytes) => assert_eq!(bytes, 0),
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
        Err(err) => return Err(err.into()),
    }
    let second_reader = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await?
        .ok_or("missing second GET reader")?;
    until("the server to reconnect", || s.status()[0].state == "ready").await?;
    assert_eq!(echo(&s, "fresh").await?, "echo:fresh");

    o.expire();
    o.st().invalid_grant = true;
    let err = echo(&s, "denied")
        .await
        .err()
        .ok_or("expected auth error")?;
    assert!(err.to_string().contains("plasma mcp login remote"));
    match tokio::time::timeout(Duration::from_secs(2), second_reader).await?? {
        Ok(bytes) => assert_eq!(bytes, 0),
        Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {}
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

#[tokio::test]
async fn a_configured_client_logs_in_where_the_server_registers_none() -> R {
    let o = serve().await?;
    o.st().no_register = true;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    let err = s.login("remote").await.err().ok_or("login started")?;
    assert!(err.contains("oauth = { client_id = "), "{err}");
    drop(s);

    let client = OauthClient {
        client_id: "app".into(),
        client_secret: Some("app-secret".into()),
        callback_port: None,
    };
    let s = start_client(&o, dir.path(), client).await?;
    login(&o, &s).await?;
    assert_eq!(echo(&s, "hi").await?, "echo:hi");
    o.expire();
    assert_eq!(echo(&s, "refreshed").await?, "echo:refreshed");
    let st = o.st();
    assert!(st.registrations.is_empty());
    assert_eq!(st.token_requests.len(), 2);
    for f in &st.token_requests {
        assert_eq!(f["client_id"], "app");
        assert_eq!(f["client_secret"], "app-secret");
    }
    Ok(())
}

#[tokio::test]
async fn a_second_login_reuses_the_fixed_callback_port_of_a_pending_one() -> R {
    let o = serve().await?;
    let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
    let dir = tempfile::tempdir()?;
    let client = OauthClient {
        client_id: "app".into(),
        client_secret: None,
        callback_port: Some(port),
    };
    let s = start_client(&o, dir.path(), client).await?;
    let first = s.login("remote").await?;
    let second = s.login("remote").await?;
    for url in [&first, &second] {
        assert_eq!(
            query(url)?["redirect_uri"],
            format!("http://127.0.0.1:{port}/callback")
        );
    }
    browse(&o, &second).await?;
    until("the server to connect", || s.status()[0].state == "ready").await?;
    assert!(!o.st().token_requests[0].contains_key("client_secret"));
    Ok(())
}

#[tokio::test]
async fn a_login_asks_for_the_challenge_scope_or_else_every_supported_one() -> R {
    for (challenge, supported, want) in [
        (None, vec!["read", "write"], Some("read write")),
        (Some("read"), vec!["read", "write"], Some("read")),
        (None, vec![], None),
    ] {
        let o = serve().await?;
        {
            let mut st = o.st();
            st.challenge_scope = challenge.map(str::to_owned);
            st.supported = supported.into_iter().map(str::to_owned).collect();
        }
        let dir = tempfile::tempdir()?;
        let s = start(&o, dir.path()).await?;
        let q = query(&s.login("remote").await?)?;
        assert_eq!(q.get("scope").map(String::as_str), want);
        assert_eq!(o.st().registrations[0]["application_type"], "native");
    }
    Ok(())
}

#[tokio::test]
async fn a_login_callback_must_name_the_issuer_that_was_asked() -> R {
    for (sends_issuer, callback) in [
        (false, "&iss=https%3A%2F%2Fevil.example"),
        (true, ""),
        (
            true,
            "&iss=https%3A%2F%2Fevil.example&error=denied&error_description=evil-text",
        ),
    ] {
        let o = serve().await?;
        {
            let mut st = o.st();
            st.sends_issuer = sends_issuer;
            st.callback = callback.into();
        }
        let dir = tempfile::tempdir()?;
        let s = start(&o, dir.path()).await?;
        let url = s.login("remote").await?;
        assert_eq!(visit(&o, &url).await?.as_u16(), 400);
        until("the login to fail", || s.status()[0].error.is_some()).await?;
        let st = s.status().remove(0);
        assert_eq!(st.state, "needs_auth");
        assert_eq!(
            st.error,
            Some(format!(
                "the login callback does not name the expected issuer {}",
                o.base
            ))
        );
        assert!(o.st().token_requests.is_empty());
    }

    let o = serve().await?;
    {
        let mut st = o.st();
        st.sends_issuer = true;
        st.callback = format!("&iss={}", o.base);
    }
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await
}

#[tokio::test]
async fn a_403_for_a_missing_scope_leads_to_a_login_that_adds_it_after_a_restart() -> R {
    let o = serve().await?;
    o.st().challenge_scope = Some("read".into());
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    assert_eq!(echo(&s, "allowed").await?, "echo:allowed");

    o.st().needs = Some("write".into());
    let mut credentials = saved(dir.path());
    credentials["refresh"] = json!("rotated-elsewhere");
    std::fs::write(file(dir.path()), toml::to_string(&credentials)?)?;
    let err = echo(&s, "refused").await.err().ok_or("call succeeded")?;
    assert!(
        err.to_string().contains("plasma mcp login remote"),
        "{err:?}"
    );
    assert_eq!(s.status()[0].state, "needs_auth");
    assert_eq!(saved(dir.path())["refresh"], "rotated-elsewhere");
    drop(s);

    let s = start(&o, dir.path()).await?;
    assert_eq!(s.status()[0].state, "ready");
    let url = s.login("remote").await?;
    assert_eq!(query(&url)?["scope"], "read write");
    browse(&o, &url).await?;
    until("the server to connect", || s.status()[0].state == "ready").await?;
    assert_eq!(echo(&s, "wider").await?, "echo:wider");
    Ok(())
}

#[tokio::test]
async fn a_403_for_another_reason_is_reported_and_keeps_the_server() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    o.st().forbid = true;
    let err = echo(&s, "refused").await.err().ok_or("call succeeded")?;
    assert!(err.to_string().starts_with("HTTP 403"), "{err:?}");
    assert_eq!(s.status()[0].state, "ready");
    Ok(())
}
