use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use plasma_mcp::{CallError, ServerCfg, Servers, Transport};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio_util::sync::CancellationToken;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;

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

struct Req {
    method: String,
    path: String,
    auth: String,
    body: String,
}

async fn read_req(sock: &mut TcpStream) -> Option<Req> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let (head_end, len) = loop {
        let n = sock.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
            let len = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (i + 4, len);
        }
    };
    while buf.len() < head_end + len {
        let n = sock.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut first = head.lines().next()?.split_whitespace();
    let (method, path) = (first.next()?.to_owned(), first.next()?.to_owned());
    let auth = head
        .lines()
        .find(|l| l.to_ascii_lowercase().starts_with("authorization:"))
        .and_then(|l| l.split_once(':'))
        .map(|(_, v)| v.trim().trim_start_matches("Bearer ").to_owned())
        .unwrap_or_default();
    let body = String::from_utf8_lossy(&buf[head_end..head_end + len]).into_owned();
    Some(Req {
        method,
        path,
        auth,
        body,
    })
}

async fn reply(sock: &mut TcpStream, status: &str, extra: &str, body: &str) {
    let out = format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n{extra}connection: close\r\ncontent-length: {}\r\n\r\n{body}",
        body.len()
    );
    let _ = sock.write_all(out.as_bytes()).await;
}

fn form(body: &str) -> HashMap<String, String> {
    url::form_urlencoded::parse(body.as_bytes())
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect()
}

fn rpc(id: &Value, result: &Value) -> String {
    json!({ "jsonrpc": "2.0", "id": id, "result": result }).to_string()
}

async fn handle(base: &str, st: &Mutex<St>, mut sock: TcpStream) {
    let Some(r) = read_req(&mut sock).await else {
        return;
    };
    let path = r.path.split('?').next().unwrap_or("").to_owned();
    match (r.method.as_str(), path.as_str()) {
        ("GET", "/.well-known/oauth-protected-resource") => {
            let b = json!({ "resource": format!("{base}/mcp"), "authorization_servers": [base] });
            reply(&mut sock, "200 OK", "", &b.to_string()).await;
        }
        ("GET", "/.well-known/oauth-authorization-server") => {
            let b = json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "registration_endpoint": format!("{base}/register"),
                "code_challenge_methods_supported": ["S256"],
            });
            reply(&mut sock, "200 OK", "", &b.to_string()).await;
        }
        ("POST", "/register") => {
            let v: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
            let redirect = v["redirect_uris"][0].as_str().unwrap_or("").to_owned();
            st.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .redirect = redirect;
            reply(&mut sock, "201 Created", "", r#"{"client_id":"cid"}"#).await;
        }
        ("POST", "/token") => token(st, &r.body, &mut sock).await,
        ("POST", "/mcp") => mcp(base, st, &r, &mut sock).await,
        ("DELETE", "/mcp") => reply(&mut sock, "200 OK", "", "{}").await,
        _ => reply(&mut sock, "405 Method Not Allowed", "", "{}").await,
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
            reply(sock, "200 OK", "", &b.to_string()).await;
        }
        Err(400) => reply(sock, "400 Bad Request", "", r#"{"error":"invalid_grant"}"#).await,
        Err(c) => reply(sock, &format!("{c} Error"), "", "{}").await,
    }
}

async fn mcp(base: &str, st: &Mutex<St>, r: &Req, sock: &mut TcpStream) {
    let ok = st
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .access
        .contains(&r.auth);
    if !ok {
        let h = format!(
            "www-authenticate: Bearer resource_metadata=\"{base}/.well-known/oauth-protected-resource\"\r\n"
        );
        return reply(sock, "401 Unauthorized", &h, "{}").await;
    }
    let v: Value = serde_json::from_str(&r.body).unwrap_or(Value::Null);
    let id = v["id"].clone();
    let body = match v["method"].as_str().unwrap_or("") {
        "initialize" => rpc(
            &id,
            &json!({ "protocolVersion": "2025-11-25", "capabilities": { "tools": {} }, "serverInfo": { "name": "t", "version": "1" } }),
        ),
        "tools/list" => rpc(
            &id,
            &json!({ "tools": [{ "name": "echo", "description": "echo", "inputSchema": { "type": "object" } }] }),
        ),
        "tools/call" => {
            let text = v["params"]["arguments"]["text"].as_str().unwrap_or("");
            rpc(
                &id,
                &json!({ "content": [{ "type": "text", "text": format!("echo:{text}") }] }),
            )
        }
        m if m.starts_with("notifications/") => {
            return reply(sock, "202 Accepted", "", "").await;
        }
        _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": "method not found" } })
            .to_string(),
    };
    reply(sock, "200 OK", "", &body).await;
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

async fn until(what: &str, mut ok: impl FnMut() -> bool) -> R {
    for _ in 0..200 {
        if ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    Err(format!("timed out waiting for {what}").into())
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
async fn a_401_needs_a_login_and_the_browser_round_trip_connects_it() -> R {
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
    Ok(())
}

#[tokio::test]
async fn a_refused_token_is_refreshed_once_and_the_rotated_refresh_token_is_saved() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    o.expire();
    assert_eq!(echo(&s, "a").await?, "echo:a");
    assert_eq!(o.st().refreshes, 1);
    assert_eq!(saved(dir.path())["refresh"], "rt2");
    assert_eq!(echo(&s, "b").await?, "echo:b");
    assert_eq!(o.st().refreshes, 1);
    Ok(())
}

#[tokio::test]
async fn concurrent_calls_share_one_refresh() -> R {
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
    assert_eq!(o.st().refreshes, 1);
    assert_eq!(saved(dir.path())["refresh"], "rt2");
    Ok(())
}

#[tokio::test]
async fn a_transient_refresh_failure_keeps_the_login_for_the_next_try() -> R {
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
    Ok(())
}

#[tokio::test]
async fn a_rejected_refresh_token_sends_the_server_back_to_needs_auth() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    o.expire();
    o.st().invalid_grant = true;
    let err = echo(&s, "a").await.err().map(|e| e.to_string());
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
async fn logout_forgets_the_tokens_and_asks_for_a_login_again() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let s = start(&o, dir.path()).await?;
    login(&o, &s).await?;
    assert!(s.logout("remote").await);
    assert!(!file(dir.path()).exists());
    until("needs_auth", || s.status()[0].state == "needs_auth").await?;
    assert!(!s.logout("nope").await);
    Ok(())
}

#[tokio::test]
async fn tokens_on_disk_are_used_by_a_new_process_without_a_login() -> R {
    let o = serve().await?;
    let dir = tempfile::tempdir()?;
    let first = start(&o, dir.path()).await?;
    login(&o, &first).await?;
    drop(first);
    let again = start(&o, dir.path()).await?;
    assert_eq!(again.status()[0].state, "ready");
    assert_eq!(echo(&again, "x").await?, "echo:x");
    Ok(())
}
