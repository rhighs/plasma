use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use ring::rand::SystemRandom;
use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;

use crate::auth::{Login, OAuth, TIMEOUT, io, now_ms, random, verifier, write_atomic_private};
use crate::error::Error;
use crate::provider::{Auth, Key, Provider};

const AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const QUOTA_SCOPE: &str = "https://www.googleapis.com/auth/generative-language.peruserquota";
const CALLBACK_PATH: &str = "/oauth2callback";
const REFRESH_MARGIN_MS: u64 = 300_000;
pub const TERMS_NOTICE: &str = "Requests on the Google AI Ultra plan follow Google's Unpaid Services terms: Google may log and review prompts and responses. https://ai.google.dev/gemini-api/terms#unpaid-services";

#[derive(Clone, PartialEq, Eq)]
pub struct GoogleClient {
    pub client_id: String,
    pub client_secret: String,
}

impl fmt::Debug for GoogleClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleClient")
            .field("client_id", &self.client_id)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GoogleCredential {
    access: String,
    refresh: String,
    expires: u64,
    account: Option<String>,
    dpop_key: String,
    dpop_nonce: Option<String>,
}

impl GoogleCredential {
    pub fn account(&self) -> Option<&str> {
        self.account.as_deref()
    }
}

impl fmt::Debug for GoogleCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GoogleCredential")
            .field("expires", &self.expires)
            .field("account", &self.account)
            .finish_non_exhaustive()
    }
}

pub fn google_client(provider: &Provider) -> Result<GoogleClient, Error> {
    match &provider.auth {
        Auth::GoogleAiUltra {
            client_id: Some(id),
            client_secret: Some(secret),
        } => Ok(GoogleClient {
            client_id: id.clone(),
            client_secret: secret.clone(),
        }),
        Auth::GoogleAiUltra { .. } => Err(Error::Auth(format!(
            "{name} needs a Google `Desktop app` OAuth client that Google has approved for the Google AI Ultra plan, and only a personal @gmail.com account with its own Ultra plan can use it. Google currently approves only the apps listed at https://aistudio.google.com/docs/google-ai-plan-in-other-apps and warns that using the plan in other apps may cost you access for good. Once you have an approved client, add [providers.{name}] oauth = {{ client_id = \"...apps.googleusercontent.com\", client_secret = \"GOCSPX-...\" }} to ~/.plasma/config.toml and run `plasma login {name}` again. Steps: docs/settings.md, \"Google AI Ultra plan\".",
            name = provider.name
        ))),
        _ => Err(Error::Auth(format!(
            "{} does not sign in with Google",
            provider.name
        ))),
    }
}

impl OAuth {
    pub fn google() -> Result<Self, Error> {
        let port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|l| l.local_addr())
            .map_err(|e| Error::Auth(format!("cannot open a loopback port: {e}")))?
            .port();
        Ok(Self {
            authorize_url: AUTHORIZE_URL.into(),
            token_url: TOKEN_URL.into(),
            redirect: format!("http://127.0.0.1:{port}{CALLBACK_PATH}"),
        })
    }

    fn google_refresh() -> Self {
        Self {
            authorize_url: AUTHORIZE_URL.into(),
            token_url: TOKEN_URL.into(),
            redirect: String::new(),
        }
    }
}

pub fn google_login_url(oauth: &OAuth, client: &GoogleClient) -> Result<Login, Error> {
    let verifier = verifier()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = URL_SAFE_NO_PAD.encode(random::<32>()?);
    let nonce = URL_SAFE_NO_PAD.encode(random::<32>()?);
    let rng = SystemRandom::new();
    let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
        .map_err(|_| Error::Auth("cannot create a DPoP key".into()))?;
    let mut url = Url::parse(&oauth.authorize_url).map_err(|e| Error::Auth(e.to_string()))?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client.client_id.as_str()),
        ("redirect_uri", oauth.redirect.as_str()),
        ("response_type", "code"),
        (
            "scope",
            &format!("openid email profile {QUOTA_SCOPE}") as &str,
        ),
        ("code_challenge", challenge.as_str()),
        ("code_challenge_method", "S256"),
        ("state", state.as_str()),
        ("nonce", nonce.as_str()),
        ("prompt", "consent"),
    ]);
    Ok(Login {
        url: url.into(),
        verifier,
        state,
        google: Some((nonce, STANDARD.encode(pkcs8.as_ref()))),
    })
}

pub async fn complete_google_login(
    http: &reqwest::Client,
    oauth: &OAuth,
    client: &GoogleClient,
    login: &Login,
    input: &str,
    cred_dir: &Path,
    name: &str,
) -> Result<GoogleCredential, Error> {
    let (nonce, dpop_key) = login
        .google
        .clone()
        .ok_or_else(|| Error::Auth("not a Google sign-in".into()))?;
    let code = crate::auth::parse_code(input.trim(), &login.state)?;
    let jti = URL_SAFE_NO_PAD.encode(Sha256::digest(code.as_bytes()));
    let proof = dpop_proof(&dpop_key, &oauth.token_url, &jti, None, None)?;
    let res = post_token(
        http,
        oauth,
        client,
        &[
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("code_verifier", &login.verifier),
            ("redirect_uri", &oauth.redirect),
        ],
        &proof,
    )
    .await?;
    let access = res.str("access_token");
    let refresh = res.str("refresh_token");
    let (200, Some(access), Some(refresh)) = (res.status, access, refresh) else {
        return Err(res.error("Google sign-in failed"));
    };
    if !res
        .str("scope")
        .unwrap_or_default()
        .split(' ')
        .any(|s| s == QUOTA_SCOPE)
    {
        return Err(Error::Auth(
            "Google did not grant access to the Google AI Ultra plan. Try signing in again.".into(),
        ));
    }
    let account = check_id_token(res.str("id_token"), &nonce, &client.client_id)?;
    let cred = GoogleCredential {
        access: access.to_owned(),
        refresh: refresh.to_owned(),
        expires: res.expiry(),
        account,
        dpop_key,
        dpop_nonce: None,
    };
    save(&path(cred_dir, name), &cred)?;
    Ok(cred)
}

pub fn google_credential(cred_dir: &Path, name: &str) -> Result<GoogleCredential, Error> {
    stored(&path(cred_dir, name), name)
}

pub async fn google_access(
    http: &reqwest::Client,
    provider: &Provider,
    cred_dir: &Path,
) -> Result<Key, Error> {
    google_access_with(http, &OAuth::google_refresh(), provider, cred_dir).await
}

pub async fn google_access_with(
    http: &reqwest::Client,
    oauth: &OAuth,
    provider: &Provider,
    cred_dir: &Path,
) -> Result<Key, Error> {
    static REFRESH: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let p = path(cred_dir, &provider.name);
    let fresh = |c: &GoogleCredential| c.expires > now_ms().saturating_add(REFRESH_MARGIN_MS);
    let cur = stored(&p, &provider.name)?;
    if fresh(&cur) {
        return Ok(Key::new(cur.access));
    }
    let _refresh = REFRESH.lock().await;
    let cur = stored(&p, &provider.name)?;
    if fresh(&cur) {
        return Ok(Key::new(cur.access));
    }
    let client = google_client(provider)?;
    let next = refresh(http, oauth, &client, &cur).await?;
    save(&p, &next)?;
    Ok(Key::new(next.access))
}

async fn refresh(
    http: &reqwest::Client,
    oauth: &OAuth,
    client: &GoogleClient,
    cur: &GoogleCredential,
) -> Result<GoogleCredential, Error> {
    let mut nonce = cur.dpop_nonce.clone();
    let mut iat = None;
    let mut res = post_refresh(http, oauth, client, cur, nonce.as_deref(), iat).await?;
    for _ in 0..2 {
        match res.str("error") {
            Some("use_dpop_nonce")
                if res.nonce.is_some() && res.nonce.as_deref() != nonce.as_deref() =>
            {
                nonce.clone_from(&res.nonce);
            }
            Some("invalid_dpop_proof") if iat.is_none() && res.server_time.is_some() => {
                iat = res.server_time;
            }
            _ => break,
        }
        res = post_refresh(http, oauth, client, cur, nonce.as_deref(), iat).await?;
    }
    let (200, Some(access)) = (res.status, res.str("access_token")) else {
        if matches!(
            res.str("error"),
            Some("invalid_grant" | "unauthorized_client")
        ) {
            return Err(Error::Auth(SIGN_IN_AGAIN.into()));
        }
        return Err(res.error("Google token refresh failed"));
    };
    Ok(GoogleCredential {
        access: access.to_owned(),
        refresh: res.str("refresh_token").unwrap_or(&cur.refresh).to_owned(),
        expires: res.expiry(),
        account: cur.account.clone(),
        dpop_key: cur.dpop_key.clone(),
        dpop_nonce: res.nonce.clone().or(nonce),
    })
}

const SIGN_IN_AGAIN: &str = "Your Google AI Ultra plan sign-in is no longer valid. Run `plasma login google-ai-ultra` or `/connect google-ai-ultra` to sign in again.";

async fn post_refresh(
    http: &reqwest::Client,
    oauth: &OAuth,
    client: &GoogleClient,
    cur: &GoogleCredential,
    nonce: Option<&str>,
    iat: Option<u64>,
) -> Result<TokenResponse, Error> {
    let jti = URL_SAFE_NO_PAD.encode(random::<24>()?);
    let proof = dpop_proof(&cur.dpop_key, &oauth.token_url, &jti, nonce, iat)?;
    post_token(
        http,
        oauth,
        client,
        &[
            ("grant_type", "refresh_token"),
            ("refresh_token", &cur.refresh),
        ],
        &proof,
    )
    .await
}

struct TokenResponse {
    status: u16,
    body: Value,
    nonce: Option<String>,
    server_time: Option<u64>,
}

impl TokenResponse {
    fn str(&self, k: &str) -> Option<&str> {
        self.body.get(k).and_then(Value::as_str)
    }

    fn expiry(&self) -> u64 {
        let secs = self
            .body
            .get("expires_in")
            .and_then(Value::as_u64)
            .unwrap_or(3599);
        now_ms().saturating_add(secs.saturating_mul(1000))
    }

    fn error(&self, prefix: &str) -> Error {
        let detail = [self.str("error"), self.str("error_description")]
            .into_iter()
            .flatten()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        Error::Auth(
            format!("{prefix}: HTTP {} {detail}", self.status)
                .trim_end()
                .to_owned(),
        )
    }
}

async fn post_token(
    http: &reqwest::Client,
    oauth: &OAuth,
    client: &GoogleClient,
    fields: &[(&str, &str)],
    dpop: &str,
) -> Result<TokenResponse, Error> {
    let body = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(fields)
        .append_pair("client_id", &client.client_id)
        .append_pair("client_secret", &client.client_secret)
        .finish();
    let res = http
        .post(&oauth.token_url)
        .timeout(TIMEOUT)
        .header("content-type", "application/x-www-form-urlencoded")
        .header("accept", "application/json")
        .header("dpop", dpop)
        .header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")))
        .body(body)
        .send()
        .await?;
    let status = res.status().as_u16();
    let header = |k: &str| {
        res.headers()
            .get(k)
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned)
    };
    let nonce = header("dpop-nonce");
    let server_time = header("date")
        .and_then(|d| crate::stream::parse_http_date(&d))
        .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok())
        .map(|d| d.as_secs());
    let text = crate::stream::read_capped_text(res, 65_536, 4096, TIMEOUT).await;
    let body = serde_json::from_str(&text).unwrap_or_else(
        |_| json!({ "error": format!("HTTP {status}"), "error_description": text }),
    );
    Ok(TokenResponse {
        status,
        body,
        nonce,
        server_time,
    })
}

fn dpop_proof(
    key_b64: &str,
    htu: &str,
    jti: &str,
    nonce: Option<&str>,
    iat: Option<u64>,
) -> Result<String, Error> {
    let bad = || Error::Auth(SIGN_IN_AGAIN.into());
    let pkcs8 = STANDARD.decode(key_b64).map_err(|_| bad())?;
    let rng = SystemRandom::new();
    let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &pkcs8, &rng)
        .map_err(|_| bad())?;
    let point = pair.public_key().as_ref();
    if point.len() != 65 || point[0] != 4 {
        return Err(bad());
    }
    let header = json!({
        "typ": "dpop+jwt",
        "alg": "ES256",
        "jwk": {
            "kty": "EC",
            "crv": "P-256",
            "x": URL_SAFE_NO_PAD.encode(&point[1..33]),
            "y": URL_SAFE_NO_PAD.encode(&point[33..]),
        },
    });
    let mut payload = json!({
        "jti": jti,
        "htm": "POST",
        "htu": htu,
        "iat": iat.unwrap_or(now_ms() / 1000),
    });
    if let Some(n) = nonce {
        payload["nonce"] = json!(n);
    }
    let input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(payload.to_string())
    );
    let sig = pair
        .sign(&rng, input.as_bytes())
        .map_err(|_| Error::Auth("cannot sign the DPoP proof".into()))?;
    Ok(format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig.as_ref())))
}

fn check_id_token(
    id_token: Option<&str>,
    nonce: &str,
    client_id: &str,
) -> Result<Option<String>, Error> {
    let invalid =
        || Error::Auth("Google sign-in returned an ID token that failed validation".into());
    let token =
        id_token.ok_or_else(|| Error::Auth("Google sign-in returned no ID token".into()))?;
    let claims: Value = token
        .split('.')
        .nth(1)
        .and_then(|p| URL_SAFE_NO_PAD.decode(p).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .ok_or_else(invalid)?;
    let s = |k: &str| claims.get(k).and_then(Value::as_str);
    let issuer_ok = matches!(
        s("iss"),
        Some("https://accounts.google.com" | "accounts.google.com")
    );
    let exp_ms = claims
        .get("exp")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        .saturating_mul(1000);
    if !issuer_ok
        || s("aud") != Some(client_id)
        || s("nonce") != Some(nonce)
        || exp_ms <= now_ms().saturating_sub(60_000)
    {
        return Err(invalid());
    }
    Ok(s("email").map(str::to_owned))
}

fn path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("{name}.toml"))
}

fn stored(p: &Path, name: &str) -> Result<GoogleCredential, Error> {
    let text = match std::fs::read_to_string(p) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(Error::Auth(format!("{name} is not logged in")));
        }
        Err(e) => return Err(io(p, e)),
    };
    toml::from_str(&text).map_err(|_| {
        io(
            p,
            format!("invalid credential TOML; run `plasma login {name}`"),
        )
    })
}

fn save(p: &Path, cred: &GoogleCredential) -> Result<(), Error> {
    let dir = p.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| io(dir, e))?;
    let body = toml::to_string(cred).map_err(|e| io(p, e))?;
    write_atomic_private(p, body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpop_proof_is_a_verifiable_es256_jwt() -> Result<(), Box<dyn std::error::Error>> {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
            .map_err(|_| "keygen")?;
        let key = STANDARD.encode(pkcs8.as_ref());
        let proof = dpop_proof(&key, TOKEN_URL, "j1", Some("n1"), Some(42))?;
        let parts: Vec<&str> = proof.split('.').collect();
        assert_eq!(parts.len(), 3);
        let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[0])?)?;
        let payload: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(parts[1])?)?;
        assert_eq!(header["alg"], "ES256");
        assert_eq!(header["typ"], "dpop+jwt");
        assert!(header["jwk"].get("d").is_none());
        assert_eq!(payload["htu"], TOKEN_URL);
        assert_eq!(payload["nonce"], "n1");
        assert_eq!(payload["iat"], 42);
        let sig = URL_SAFE_NO_PAD.decode(parts[2])?;
        assert_eq!(sig.len(), 64);
        let mut point = vec![4u8];
        point.extend(URL_SAFE_NO_PAD.decode(header["jwk"]["x"].as_str().ok_or("x")?)?);
        point.extend(URL_SAFE_NO_PAD.decode(header["jwk"]["y"].as_str().ok_or("y")?)?);
        ring::signature::UnparsedPublicKey::new(&ring::signature::ECDSA_P256_SHA256_FIXED, point)
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &sig)
            .map_err(|_| "signature does not verify")?;
        Ok(())
    }

    #[test]
    fn id_token_must_match_client_and_nonce() {
        let claims = |aud: &str, nonce: &str| {
            let body = json!({
                "iss": "https://accounts.google.com",
                "aud": aud,
                "nonce": nonce,
                "exp": now_ms() / 1000 + 600,
                "email": "a@b.c",
            });
            format!("x.{}.y", URL_SAFE_NO_PAD.encode(body.to_string()))
        };
        assert_eq!(
            check_id_token(Some(&claims("cid", "n")), "n", "cid")
                .ok()
                .flatten()
                .as_deref(),
            Some("a@b.c")
        );
        assert!(check_id_token(Some(&claims("other", "n")), "n", "cid").is_err());
        assert!(check_id_token(Some(&claims("cid", "bad")), "n", "cid").is_err());
        assert!(check_id_token(None, "n", "cid").is_err());
    }
}
