use std::path::PathBuf;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt;
use plasma_provider::{
    Error, Key, Message, ModelRequest, OAuth, Part, Role, access, anthropic_access,
    anthropic_credential, anthropic_login_url, builtins, callback, complete_anthropic_login,
    complete_login, http_client, key, login_url, logout, logout_provider, save_key, stream,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use url::Url;

mod common;
use common::serve;

type Test = Result<(), Box<dyn std::error::Error>>;

fn tmp(name: &str) -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-auth-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

async fn token_server(
    body: Value,
) -> std::io::Result<(String, JoinHandle<std::io::Result<String>>)> {
    let body = body.to_string().into_bytes();
    let head = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    serve(&head, vec![body], Duration::ZERO).await
}

fn jwt(claims: Value) -> String {
    format!("h.{}.s", URL_SAFE_NO_PAD.encode(claims.to_string()))
}

fn oauth(token_url: &str) -> OAuth {
    OAuth {
        token_url: format!("{token_url}/oauth/token"),
        ..OAuth::default()
    }
}

fn form(req: &str) -> Vec<(String, String)> {
    url::form_urlencoded::parse(body_of(req).as_bytes())
        .into_owned()
        .collect()
}

fn params(url: &str) -> Result<Vec<(String, String)>, url::ParseError> {
    Ok(Url::parse(url)?.query_pairs().into_owned().collect())
}

fn param(ps: &[(String, String)], k: &str) -> Option<String> {
    ps.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())
}

fn body_of(req: &str) -> &str {
    req.split_once("\r\n\r\n").map_or("", |(_, b)| b)
}

fn header<'a>(req: &'a str, name: &str) -> Option<&'a str> {
    req.lines().find_map(|l| {
        l.split_once(':')
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    })
}

#[tokio::test]
async fn malformed_credentials_never_expose_source_tokens() -> Test {
    let dir = tmp("malformed")?;
    let path = dir.join("chatgpt.toml");
    let http = http_client()?;
    let offline = oauth("http://127.0.0.1:1");
    for source in [
        "access = \"ACCESS_SENTINEL\" REFRESH_SENTINEL ACCOUNT_SENTINEL",
        "access = \"ACCESS_SENTINEL\"\nrefresh = \"REFRESH_SENTINEL\"\naccount = \"ACCOUNT_SENTINEL\"\nexpires = \"EXPIRY_SENTINEL\"\n",
    ] {
        std::fs::write(&path, source)?;
        let error = access(&http, &offline, &dir)
            .await
            .err()
            .ok_or("accepted invalid credentials")?;
        assert!(matches!(error, Error::Auth(_)));
        for rendered in [error.to_string(), format!("{error:?}")] {
            assert!(rendered.contains("invalid credential TOML"));
            assert!(rendered.contains("chatgpt.toml"));
            for secret in [
                "ACCESS_SENTINEL",
                "REFRESH_SENTINEL",
                "ACCOUNT_SENTINEL",
                "EXPIRY_SENTINEL",
            ] {
                assert!(!rendered.contains(secret), "{rendered}");
            }
        }
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn the_login_url_matches_the_codex_flow() -> Test {
    let gpt = login_url(&OAuth::default())?;
    let ps = params(&gpt.url)?;
    assert!(
        gpt.url
            .starts_with("https://auth.openai.com/oauth/authorize?")
    );
    assert_eq!(
        param(&ps, "client_id").as_deref(),
        Some("app_EMoamEEZ73f0CkXaXp7hrann")
    );
    assert_eq!(param(&ps, "code_challenge_method").as_deref(), Some("S256"));
    assert_eq!(
        param(&ps, "code_challenge"),
        Some(URL_SAFE_NO_PAD.encode(Sha256::digest(gpt.verifier.as_bytes())))
    );
    assert_eq!(param(&ps, "state"), Some(gpt.state.clone()));
    assert_ne!(gpt.state, gpt.verifier);
    assert!(!format!("{gpt:?}").contains(&gpt.verifier));
    Ok(())
}

#[tokio::test]
async fn chatgpt_login_exchanges_and_stores_a_private_credential() -> Test {
    let dir = tmp("chatgpt")?;
    let (url, server) = token_server(json!({
        "access_token": "at-secret",
        "refresh_token": "rt-secret",
        "id_token": jwt(json!({ "https://api.openai.com/auth": { "chatgpt_account_id": "acct_1" } })),
        "expires_in": 3600,
    }))
    .await?;
    let o = oauth(&url);
    let login = login_url(&o)?;
    let redirect = format!(
        "http://localhost:1455/auth/callback?code=c1&state={}",
        login.state
    );
    let cred = complete_login(&http_client()?, &o, &login, &redirect, &dir).await?;
    let req = server.await??;
    assert!(req.starts_with("POST /oauth/token "));
    let form = form(&req);
    assert_eq!(
        param(&form, "grant_type").as_deref(),
        Some("authorization_code")
    );
    assert_eq!(param(&form, "code").as_deref(), Some("c1"));
    assert_eq!(param(&form, "code_verifier"), Some(login.verifier.clone()));

    assert_eq!(cred.account(), Some("acct_1"));
    let shown = format!("{cred:?}");
    assert!(
        !shown.contains("at-secret") && !shown.contains("rt-secret"),
        "{shown}"
    );
    let file = dir.join("chatgpt.toml");
    assert!(std::fs::read_to_string(&file)?.contains("rt-secret"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file)?.permissions().mode() & 0o777,
            0o600
        );
    }
    logout(&dir)?;
    assert!(!file.exists());
    logout(&dir)?;
    Ok(())
}

#[tokio::test]
async fn a_wrong_state_or_provider_error_never_reaches_the_token_endpoint() -> Test {
    let dir = tmp("state")?;
    let o = oauth("http://127.0.0.1:9");
    let login = login_url(&o)?;
    let http = http_client()?;
    let bad = complete_login(
        &http,
        &o,
        &login,
        "http://localhost:1455/auth/callback?code=c1&state=wrong",
        &dir,
    )
    .await;
    assert!(matches!(bad, Err(Error::Auth(m)) if m.contains("state")));
    let missing_state = complete_login(
        &http,
        &o,
        &login,
        "http://localhost:1455/auth/callback?code=c1",
        &dir,
    )
    .await;
    assert!(matches!(missing_state, Err(Error::Auth(m)) if m.contains("state")));
    let denied = complete_login(
        &http,
        &o,
        &login,
        "http://localhost/cb?error=access_denied",
        &dir,
    )
    .await;
    assert!(matches!(denied, Err(Error::Auth(m)) if m == "access_denied"));
    assert!(!dir.join("chatgpt.toml").exists());
    Ok(())
}

#[tokio::test]
async fn concurrent_callers_share_one_refresh() -> Test {
    let dir = tmp("refresh")?;
    let http = http_client()?;
    let (url, server) =
        token_server(json!({ "access_token": "old", "refresh_token": "rt-1", "expires_in": 0 }))
            .await?;
    let o = oauth(&url);
    let login = login_url(&o)?;
    complete_login(&http, &o, &login, "abc", &dir).await?;
    server.await??;

    let (url, server) = token_server(json!({ "access_token": "new", "expires_in": 3600 })).await?;
    let o = oauth(&url);
    let (a, b) = tokio::join!(access(&http, &o, &dir), access(&http, &o, &dir));
    assert_eq!((a?, b?), (Key::new("new"), Key::new("new")));
    let req = server.await??;
    assert_eq!(param(&form(&req), "refresh_token").as_deref(), Some("rt-1"));
    assert_eq!(access(&http, &o, &dir).await?, Key::new("new"));
    assert!(std::fs::read_to_string(dir.join("chatgpt.toml"))?.contains("rt-1"));
    Ok(())
}

#[tokio::test]
async fn the_loopback_callback_returns_the_redirect() -> Test {
    let port = TcpListener::bind("127.0.0.1:0").await?.local_addr()?.port();
    let o = OAuth {
        redirect: format!("http://localhost:{port}/auth/callback"),
        ..OAuth::default()
    };
    let login = login_url(&o)?;
    let state = login.state.clone();
    let waiting = tokio::spawn(async move { callback(&o, &login).await });
    let get = |path: String| async move {
        let mut sock = loop {
            match TcpStream::connect(("127.0.0.1", port)).await {
                Ok(s) => break s,
                Err(_) => tokio::time::sleep(Duration::from_millis(20)).await,
            }
        };
        sock.write_all(format!("GET {path} HTTP/1.1\r\nhost: localhost\r\n\r\n").as_bytes())
            .await?;
        let mut res = String::new();
        sock.read_to_string(&mut res).await?;
        Ok::<String, std::io::Error>(res)
    };
    assert!(
        get("/auth/callback?code=c1".into())
            .await?
            .starts_with("HTTP/1.1 400")
    );
    assert!(
        get("/auth/callback?code=c1&state=wrong".into())
            .await?
            .starts_with("HTTP/1.1 400")
    );
    assert!(
        get(format!("/auth/callback?state={state}"))
            .await?
            .starts_with("HTTP/1.1 400")
    );
    assert!(
        get(format!("/auth/callback?code=c9&state={state}"))
            .await?
            .starts_with("HTTP/1.1 200")
    );
    let redirect = waiting.await??;
    let ps = params(&redirect)?;
    assert_eq!(param(&ps, "code").as_deref(), Some("c9"));
    Ok(())
}

#[tokio::test]
async fn chatgpt_requests_carry_the_codex_headers_and_no_output_limit() -> Test {
    let dir = tmp("chatgpt-req")?;
    let http = http_client()?;
    let (url, server) = token_server(json!({
        "access_token": jwt(json!({ "chatgpt_account_id": "acct_2" })),
        "refresh_token": "rt",
        "expires_in": 3600,
    }))
    .await?;
    let o = oauth(&url);
    complete_login(&http, &o, &login_url(&o)?, "c1", &dir).await?;
    server.await??;
    let mut provider = builtins()
        .into_iter()
        .find(|c| c.name == "chatgpt")
        .ok_or("provider")?;
    let k = key(&http, &provider, &dir).await?.ok_or("no key")?;

    let sse = std::fs::read(format!(
        "{}/tests/fixtures/openai_responses.sse",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    let (url, server) = serve(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        vec![sse],
        Duration::ZERO,
    )
    .await?;
    provider.base_url = url;
    let req = ModelRequest {
        model: "m".into(),
        system: None,
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hi".into())],
        }],
        tools: Vec::new(),
        max_tokens: Some(1000),
        effort: None,
        budget: None,
        clear: None,
        cache_key: None,
    };
    let out: Vec<_> = stream(&http, &provider, Some(&k), &req, Duration::from_secs(5))
        .await?
        .collect()
        .await;
    assert!(out.iter().all(Result::is_ok), "{out:?}");
    let req = server.await??;
    assert!(req.starts_with("POST /responses "));
    assert!(header(&req, "authorization").is_some_and(|v| v.starts_with("Bearer h.")));
    assert_eq!(header(&req, "originator"), Some("opencode"));
    assert_eq!(header(&req, "chatgpt-account-id"), Some("acct_2"));
    let body: Value = serde_json::from_str(body_of(&req))?;
    assert!(body.get("max_output_tokens").is_none(), "{body}");
    assert_eq!(body["reasoning"]["summary"], "auto");
    assert!(body["reasoning"].get("effort").is_none());
    assert_eq!(body["include"], json!(["reasoning.encrypted_content"]));
    Ok(())
}

#[tokio::test]
async fn anthropic_oauth_login_refresh_and_bearer_headers_work() -> Test {
    let dir = tmp("anthropic-oauth")?;
    let http = http_client()?;
    let (url, server) = token_server(json!({
        "access_token": "sk-ant-oat-fresh",
        "refresh_token": "rt-ant-1",
        "expires_in": 3600,
    }))
    .await?;
    let o = OAuth {
        token_url: url,
        ..OAuth::anthropic()
    };
    let login = anthropic_login_url(&o)?;
    assert!(login.url.starts_with("https://claude.ai/oauth/authorize?"));
    let ps = params(&login.url)?;
    assert_eq!(param(&ps, "response_type").as_deref(), Some("code"));
    assert_eq!(param(&ps, "code_challenge_method").as_deref(), Some("S256"));
    let expected_challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(login.verifier.as_bytes()));
    assert_eq!(
        param(&ps, "code_challenge").as_deref(),
        Some(expected_challenge.as_str())
    );

    let input = format!("auth-code-1#{}", login.state);
    complete_anthropic_login(&http, &o, &login, &input, &dir).await?;
    let raw_token_req = server.await??;
    assert!(header(&raw_token_req, "content-type").is_some_and(|v| v.contains("application/json")));
    let token_body: Value = serde_json::from_str(body_of(&raw_token_req))?;
    assert_eq!(token_body["grant_type"], "authorization_code");
    assert_eq!(token_body["code"], "auth-code-1");
    assert_eq!(token_body["state"], login.state);
    assert_eq!(token_body["code_verifier"], login.verifier);
    assert!(anthropic_credential(&dir).is_ok());

    let mut provider = builtins()
        .into_iter()
        .find(|c| c.name == "anthropic")
        .ok_or("anthropic preset")?;
    let k = anthropic_access(&http, &o, &dir).await?;
    let sse = std::fs::read(format!(
        "{}/tests/fixtures/anthropic.sse",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    let (url, server) = serve(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        vec![sse.clone()],
        Duration::ZERO,
    )
    .await?;
    provider.base_url = url;
    let req = ModelRequest {
        model: "claude-sonnet-4-5".into(),
        system: Some("hi".into()),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hello".into())],
        }],
        tools: Vec::new(),
        max_tokens: Some(1000),
        effort: None,
        budget: None,
        clear: None,
        cache_key: None,
    };
    let out: Vec<_> = stream(&http, &provider, Some(&k), &req, Duration::from_secs(5))
        .await?
        .collect()
        .await;
    assert!(out.iter().all(Result::is_ok), "{out:?}");
    let raw = server.await??;
    assert!(raw.starts_with("POST /messages "));
    assert_eq!(
        header(&raw, "authorization"),
        Some("Bearer sk-ant-oat-fresh")
    );
    assert!(header(&raw, "x-api-key").is_none());
    assert_eq!(header(&raw, "anthropic-version"), Some("2023-06-01"));
    assert!(header(&raw, "anthropic-beta").is_some_and(|v| v.contains("oauth-2025-04-20")));
    assert!(
        header(&raw, "user-agent").is_some_and(|v| v.starts_with("plasma/")),
        "must identify honestly as plasma"
    );

    // Switching to an API key removes anthropic.toml and uses x-api-key.
    save_key(&dir, "anthropic", "sk-ant-api03-plain")?;
    assert!(anthropic_credential(&dir).is_err());
    let (url, server) = serve(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        vec![sse],
        Duration::ZERO,
    )
    .await?;
    provider.base_url = url;
    let k = Key::new("sk-ant-api03-plain");
    let out: Vec<_> = stream(&http, &provider, Some(&k), &req, Duration::from_secs(5))
        .await?
        .collect()
        .await;
    assert!(out.iter().all(Result::is_ok), "{out:?}");
    let raw = server.await??;
    assert_eq!(header(&raw, "x-api-key"), Some("sk-ant-api03-plain"));
    assert!(header(&raw, "authorization").is_none());

    logout_provider(&dir, "anthropic")?;
    assert!(!dir.join("anthropic").exists());
    assert!(!dir.join("anthropic.toml").exists());
    Ok(())
}

#[test]
fn builtin_presets_include_anthropic_chatgpt_opencode_and_popular_endpoints() {
    let names: Vec<String> = builtins().into_iter().map(|p| p.name).collect();
    for expected in [
        "anthropic",
        "chatgpt",
        "openai",
        "openrouter",
        "opencode",
        "opencode-go",
        "deepseek",
        "groq",
        "mistral",
        "xai",
        "together",
        "cerebras",
        "fireworks",
        "ollama",
        "lmstudio",
        "openai-compatible",
    ] {
        assert!(
            names.iter().any(|n| n == expected),
            "missing builtin preset {expected} in {names:?}"
        );
    }
}

#[test]
fn public_provider_types_preserve_send_and_sync_contracts() {
    fn assert_send<T: Send>() {}
    fn assert_send_sync<T: Send + Sync>() {}

    assert_send::<plasma_provider::DeltaStream>();
    assert_send_sync::<plasma_provider::Provider>();
    assert_send_sync::<plasma_provider::ModelRequest>();
    assert_send_sync::<plasma_provider::Credential>();
    assert_send_sync::<plasma_provider::OAuth>();
    assert_send_sync::<plasma_provider::Login>();
    assert_send_sync::<plasma_provider::Key>();
    assert_send_sync::<plasma_provider::Error>();
}

#[tokio::test]
async fn cross_process_refresh_race_adopts_peer_rotated_credentials() -> Test {
    let dir = tmp("peer-refresh")?;
    let http = http_client()?;
    let expired = "access = \"old-access\"\nrefresh = \"rt-old\"\nexpires = 1\n";
    let fresh = "access = \"peer-access\"\nrefresh = \"rt-peer\"\nexpires = 9999999999999\n";

    // ChatGPT: server simulates another process rotating the credential before returning 400.
    let chatgpt_file = dir.join("chatgpt.toml");
    std::fs::write(&chatgpt_file, expired)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/oauth/token", listener.local_addr()?);
    let file_for_srv = chatgpt_file.clone();
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf).await?;
        std::fs::write(&file_for_srv, fresh)?;
        let body = r#"{"error":"invalid_grant","error_description":"refresh token already used"}"#;
        let resp = format!(
            "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(resp.as_bytes()).await?;
        sock.shutdown().await?;
        std::io::Result::Ok(())
    });
    let o = OAuth {
        token_url: url,
        ..OAuth::default()
    };
    let got = access(&http, &o, &dir).await?;
    srv.await??;
    assert_eq!(got, Key::new("peer-access"));

    // Anthropic: same peer-rotation adoption.
    let ant_file = dir.join("anthropic.toml");
    std::fs::write(&ant_file, expired)?;
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/v1/oauth/token", listener.local_addr()?);
    let file_for_srv = ant_file.clone();
    let srv = tokio::spawn(async move {
        let (mut sock, _) = listener.accept().await?;
        let mut buf = vec![0u8; 4096];
        let _ = sock.read(&mut buf).await?;
        std::fs::write(&file_for_srv, fresh)?;
        let body = r#"{"error":"invalid_grant"}"#;
        let resp = format!(
            "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        );
        sock.write_all(resp.as_bytes()).await?;
        sock.shutdown().await?;
        std::io::Result::Ok(())
    });
    let o = OAuth {
        token_url: url,
        ..OAuth::anthropic()
    };
    let got = anthropic_access(&http, &o, &dir).await?;
    srv.await??;
    assert_eq!(anthropic_credential(&dir)?.expires(), 9_999_999_999_999);
    // Verify the adopted Anthropic OAuth key carries `Bearer peer-access`.
    let sse = std::fs::read(format!(
        "{}/tests/fixtures/anthropic.sse",
        env!("CARGO_MANIFEST_DIR")
    ))?;
    let (stream_url, stream_srv) = serve(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n",
        vec![sse],
        Duration::ZERO,
    )
    .await?;
    let mut ant_provider = builtins()
        .into_iter()
        .find(|c| c.name == "anthropic")
        .ok_or("anthropic preset")?;
    ant_provider.base_url = stream_url;
    let req = ModelRequest {
        model: "claude-sonnet-4-5".into(),
        system: None,
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Text("hi".into())],
        }],
        tools: Vec::new(),
        max_tokens: Some(1000),
        effort: None,
        budget: None,
        clear: None,
        cache_key: None,
    };
    let out: Vec<_> = stream(
        &http,
        &ant_provider,
        Some(&got),
        &req,
        Duration::from_secs(5),
    )
    .await?
    .collect()
    .await;
    assert!(out.iter().all(Result::is_ok), "{out:?}");
    let raw = stream_srv.await??;
    assert_eq!(header(&raw, "authorization"), Some("Bearer peer-access"));

    // Without a peer rotation on disk, the refresh error is still returned.
    std::fs::write(&chatgpt_file, expired)?;
    let (err_url, err_srv) = serve(
        "HTTP/1.1 400 Bad Request\r\ncontent-type: application/json\r\ncontent-length: 25\r\nconnection: close\r\n\r\n",
        vec![br#"{"error":"invalid_grant"}"#.to_vec()],
        Duration::ZERO,
    )
    .await?;
    let o = oauth(&err_url);
    let err = access(&http, &o, &dir)
        .await
        .err()
        .ok_or("expected refresh error")?;
    err_srv.await??;
    assert!(matches!(err, Error::Auth(m) if m.contains("invalid_grant")));
    std::fs::remove_dir_all(dir)?;
    Ok(())
}

#[test]
fn concurrent_save_key_uses_unique_private_temp_files() -> Test {
    let dir = tmp("save-key-race")?;
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let dir = dir.clone();
            std::thread::spawn(move || {
                for j in 0..10 {
                    save_key(&dir, "openai", &format!("sk-{i}-{j}"))?;
                }
                Ok::<(), Error>(())
            })
        })
        .collect();
    for h in handles {
        h.join().map_err(|_| "thread panicked")??;
    }
    let saved = std::fs::read_to_string(dir.join("openai"))?;
    assert!(saved.starts_with("sk-"), "{saved}");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(dir.join("openai"))?.permissions().mode() & 0o777,
            0o600
        );
    }
    for entry in std::fs::read_dir(&dir)? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        assert!(!name.ends_with(".tmp"), "leftover temp file: {name}");
    }
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
