use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use futures_util::StreamExt;
use plasma_provider::{
    Auth, Delta, Finish, Message, ModelRequest, OAuth, Part, Role, Tool, builtins, callback,
    complete_google_login, google_access_with, google_client, google_credential, google_login_url,
    http_client, stream,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use url::Url;

type Test = Result<(), Box<dyn std::error::Error>>;

const CLIENT_ID: &str = "test-client.apps.googleusercontent.com";
const SCOPE: &str = "https://www.googleapis.com/auth/generative-language.peruserquota";

#[derive(Default)]
struct Google {
    nonce: String,
    requests: Vec<(String, Value, String)>,
}

fn decode(part: &str) -> Value {
    URL_SAFE_NO_PAD
        .decode(part)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

fn verify_dpop(proof: &str, htu: &str) -> Value {
    let parts: Vec<&str> = proof.split('.').collect();
    assert_eq!(parts.len(), 3, "{proof}");
    let header = decode(parts[0]);
    assert_eq!(header["typ"], "dpop+jwt");
    let mut point = vec![4u8];
    for k in ["x", "y"] {
        point.extend(
            URL_SAFE_NO_PAD
                .decode(header["jwk"][k].as_str().unwrap_or_default())
                .unwrap_or_default(),
        );
    }
    let sig = URL_SAFE_NO_PAD.decode(parts[2]).unwrap_or_default();
    assert!(
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, point)
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .is_ok(),
        "DPoP signature verifies"
    );
    let payload = decode(parts[1]);
    assert_eq!(payload["htm"], "POST");
    assert_eq!(payload["htu"], htu);
    payload
}

async fn read_request(sock: &mut TcpStream) -> std::io::Result<String> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = sock.read(&mut tmp).await?;
        buf.extend_from_slice(&tmp[..n]);
        let text = String::from_utf8_lossy(&buf).to_string();
        if let Some(end) = text.find("\r\n\r\n") {
            let len = text[..end]
                .lines()
                .find_map(|l| {
                    l.to_ascii_lowercase()
                        .strip_prefix("content-length:")
                        .and_then(|v| v.trim().parse::<usize>().ok())
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + len {
                return Ok(text);
            }
        }
        if n == 0 {
            return Ok(text);
        }
    }
}

fn header<'a>(req: &'a str, name: &str) -> Option<&'a str> {
    req.lines().find_map(|l| {
        l.split_once(':')
            .filter(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.trim())
    })
}

fn respond(status: &str, extra: &str, kind: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: {kind}\r\n{extra}content-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn handle(base: &str, req: &str, google: &Mutex<Google>) -> String {
    let line = req.lines().next().unwrap_or_default().to_owned();
    let body = req.split_once("\r\n\r\n").map_or("", |(_, b)| b);
    let mut g = google.lock().unwrap_or_else(|e| e.into_inner());
    if line.starts_with("POST /token ") {
        let form: Vec<(String, String)> = url::form_urlencoded::parse(body.as_bytes())
            .into_owned()
            .collect();
        let get = |k: &str| {
            form.iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(get("client_id"), CLIENT_ID);
        assert_eq!(get("client_secret"), "test-secret");
        let proof = verify_dpop(
            header(req, "dpop").unwrap_or_default(),
            &format!("{base}/token"),
        );
        g.requests
            .push((get("grant_type"), proof.clone(), String::new()));
        return match get("grant_type").as_str() {
            "authorization_code" => {
                assert_eq!(
                    proof["jti"],
                    URL_SAFE_NO_PAD.encode(Sha256::digest(get("code").as_bytes()))
                );
                let id = json!({
                    "iss": "https://accounts.google.com",
                    "aud": CLIENT_ID,
                    "nonce": g.nonce,
                    "exp": 4_102_444_800u64,
                    "email": "someone@gmail.com",
                });
                let id = format!("h.{}.s", URL_SAFE_NO_PAD.encode(id.to_string()));
                let out = json!({
                    "access_token": "access-1",
                    "refresh_token": "refresh-1",
                    "expires_in": 0,
                    "scope": format!("openid {SCOPE} email"),
                    "token_type": "DPoP",
                    "id_token": id,
                });
                respond("200 OK", "", "application/json", &out.to_string())
            }
            "refresh_token" if proof["nonce"] != "server-nonce" => {
                assert_eq!(get("refresh_token"), "refresh-1");
                respond(
                    "400 Bad Request",
                    "dpop-nonce: server-nonce\r\n",
                    "application/json",
                    r#"{"error":"use_dpop_nonce"}"#,
                )
            }
            "refresh_token" => respond(
                "200 OK",
                "",
                "application/json",
                r#"{"access_token":"access-2","expires_in":3599,"token_type":"DPoP"}"#,
            ),
            _ => respond("400 Bad Request", "", "application/json", "{}"),
        };
    }
    if line.starts_with("POST /v1beta/interactions:createPerUserQuota ") {
        let auth = header(req, "authorization").unwrap_or_default().to_owned();
        g.requests.push((
            "interactions".into(),
            serde_json::from_str(body).unwrap_or(Value::Null),
            auth,
        ));
        let sse = std::fs::read_to_string(format!(
            "{}/tests/fixtures/google_interactions.sse",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap_or_default();
        return respond("200 OK", "", "text/event-stream", &sse);
    }
    respond("404 Not Found", "", "text/plain", "")
}

async fn fake_google() -> std::io::Result<(String, Arc<Mutex<Google>>)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let google = Arc::new(Mutex::new(Google::default()));
    let (b, g) = (base.clone(), Arc::clone(&google));
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let (b, g) = (b.clone(), Arc::clone(&g));
            tokio::spawn(async move {
                let req = read_request(&mut sock).await?;
                let res = handle(&b, &req, &g);
                sock.write_all(res.as_bytes()).await?;
                sock.shutdown().await
            });
        }
    });
    Ok((base, google))
}

fn tmp() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("plasma-google-ultra-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

#[tokio::test]
async fn ultra_login_refresh_and_tool_call_against_a_fake_google() -> Test {
    let (base, google) = fake_google().await?;
    let dir = tmp()?;
    let mut provider = builtins()
        .into_iter()
        .find(|p| p.name == "google-ai-ultra")
        .ok_or("no google-ai-ultra preset")?;
    let missing = google_client(&provider).err().ok_or("accepted no client")?;
    assert!(
        missing.to_string().contains("docs/settings.md"),
        "{missing}"
    );
    provider.auth = Auth::GoogleAiUltra {
        client_id: Some(CLIENT_ID.into()),
        client_secret: Some("test-secret".into()),
    };
    provider.base_url = format!("{base}/v1beta");
    let client = google_client(&provider)?;
    let oauth = OAuth {
        authorize_url: format!("{base}/auth"),
        token_url: format!("{base}/token"),
        ..OAuth::google()?
    };

    let login = google_login_url(&oauth, &client)?;
    let url = Url::parse(&login.url)?;
    let q = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default()
    };
    assert_eq!(q("client_id"), CLIENT_ID);
    assert_eq!(q("scope"), format!("openid email profile {SCOPE}"));
    assert_eq!(q("code_challenge_method"), "S256");
    assert_eq!(q("prompt"), "consent");
    google.lock().map_err(|_| "lock")?.nonce = q("nonce");

    let browser = format!("{}?code=the-code&state={}", q("redirect_uri"), q("state"));
    let http = http_client()?;
    let (input, page) = tokio::join!(callback(&oauth, &login), http.get(&browser).send());
    assert!(page?.text().await?.contains("logged in"));
    let cred = complete_google_login(
        &http,
        &oauth,
        &client,
        &login,
        &input?,
        &dir,
        &provider.name,
    )
    .await?;
    assert_eq!(cred.account(), Some("someone@gmail.com"));
    let saved = std::fs::read_to_string(dir.join("google-ai-ultra.toml"))?;
    assert!(saved.contains("refresh-1"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.join("google-ai-ultra.toml"))?
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    let key = google_access_with(&http, &oauth, &provider, &dir).await?;
    google_access_with(&http, &oauth, &provider, &dir).await?;
    let saved = std::fs::read_to_string(dir.join("google-ai-ultra.toml"))?;
    assert!(saved.contains("access-2") && saved.contains("server-nonce"));
    assert_eq!(
        google_credential(&dir, &provider.name)?.account(),
        Some("someone@gmail.com")
    );

    let req = ModelRequest {
        model: "gemini-4-hydrogen".into(),
        system: Some("be brief".into()),
        messages: vec![Message {
            role: Role::User,
            parts: vec![Part::Text("read a.txt".into())],
        }],
        tools: vec![Tool {
            name: "read".into(),
            description: "Read a file".into(),
            schema: json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
        }],
        max_tokens: None,
        effort: None,
        budget: None,
        clear: None,
        cache_key: None,
    };
    let deltas: Vec<Delta> = stream(&http, &provider, Some(&key), &req, Duration::from_secs(5))
        .await?
        .collect::<Vec<_>>()
        .await
        .into_iter()
        .collect::<Result<_, _>>()?;
    let text: String = deltas
        .iter()
        .filter_map(|d| match d {
            Delta::Text(t) => Some(t.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "Hello world");
    let args: String = deltas
        .iter()
        .filter_map(|d| match d {
            Delta::ToolArgs { fragment, .. } => Some(fragment.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        serde_json::from_str::<Value>(&args)?,
        json!({ "path": "a.txt" })
    );
    assert!(
        deltas
            .iter()
            .any(|d| matches!(d, Delta::ToolStart { name, .. } if name == "read"))
    );
    assert!(deltas.contains(&Delta::Finish(Finish::ToolUse)));

    let log = std::mem::take(&mut google.lock().map_err(|_| "lock")?.requests);
    let kinds: Vec<&str> = log.iter().map(|(k, _, _)| k.as_str()).collect();
    assert_eq!(
        kinds,
        [
            "authorization_code",
            "refresh_token",
            "refresh_token",
            "interactions"
        ]
    );
    assert!(log[1].1.get("nonce").is_none());
    assert_eq!(log[2].1["nonce"], "server-nonce");
    let (_, body, auth) = &log[3];
    assert_eq!(auth, "Bearer access-2");
    assert_eq!(body["model"], "gemini-4-hydrogen");
    assert_eq!(body["stream"], true);
    assert_eq!(body["tools"][0]["name"], "read");
    std::fs::remove_dir_all(dir)?;
    Ok(())
}
