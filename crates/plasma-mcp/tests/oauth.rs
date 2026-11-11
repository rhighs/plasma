use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use plasma_mcp::{CallError, ServerCfg, Servers, Transport};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::{TcpListener, TcpStream};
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
            let b = json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] });
            send(&mut sock, "200 OK", &[], &b.to_string()).await;
        }
        ("GET", "/.well-known/oauth-authorization-server") => {
            let b = json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "registration_endpoint": format!("{base}/register"),
                "code_challenge_methods_supported": ["S256"],
            });
            send(&mut sock, "200 OK", &[], &b.to_string()).await;
        }
        ("POST", "/register") => {
            let redirect = r.body["redirect_uris"][0].as_str().unwrap_or("").to_owned();
            st.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .redirect = redirect;
            send(&mut sock, "201 Created", &[], r#"{"client_id":"cid"}"#).await;
        }
        ("POST", "/token") => token(st, &r.raw, &mut sock).await,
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
                && f.get("client_id").map(String::as_str) == Some("cid");
            if ok { Ok(()) } else { Err(400) }
        }
        .map(|()| {
            s.issued += 1;
            let (at, rt) = (format!("at{}", s.issued), format!("rt{}", s.issued));
            s.access.insert(at.clone());
            s.refresh = Some(rt.clone());
            (at, rt)
        })
    };
    match out {
        Ok((at, rt)) => {
            let b = json!({ "access_token": at, "refresh_token": rt, "expires_in": 3600 });
            send(sock, "200 OK", &[], &b.to_string()).await;
        }
        Err(400) => send(sock, "400 Bad Request", &[], r#"{"error":"invalid_grant"}"#).await,
        Err(c) => send(sock, &format!("{c} Error"), &[], "{}").await,
    }
}

async fn mcp(base: &str, st: &Mutex<St>, auth: &str, v: &Value, sock: &mut TcpStream) {
    let ok = st
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .access
        .contains(auth);
    if !ok {
        let h = format!("Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\"");
        return send(sock, "401 Unauthorized", &[("www-authenticate", &h)], "{}").await;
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
    let st = Arc::new(Mutex::new(St::default()));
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
        },
        tools: None,
        timeout: Duration::from_secs(20),
    }
}

async fn start(o: &Oauth, dir: &std::path::Path) -> R<Servers> {
    let s = Servers::start_with(
        vec![cfg(o)],
        &plasma_provider::http_client()?,
        std::env::temp_dir(),
        Some(dir.to_owned()),
    );
    s.settled(Duration::from_secs(20)).await;
    Ok(s)
}

async fn browse(o: &Oauth, url: &str) -> R {
    let u = url::Url::parse(url)?;
    let q: HashMap<String, String> = u
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    assert_eq!(q["code_challenge_method"], "S256");
    assert_eq!(q["resource"], format!("{}/mcp", o.base));
    assert_eq!(q["client_id"], "cid");
    o.st().challenge = q["code_challenge"].clone();
    let back = format!("{}?code=the-code&state={}", q["redirect_uri"], q["state"]);
    let res = plasma_provider::http_client()?.get(back).send().await?;
    assert!(res.status().is_success());
    Ok(())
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
