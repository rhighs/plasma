use std::collections::VecDeque;
use std::pin::Pin;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use serde_json::json;

use crate::error::Error;
use crate::provider::{Auth, Key, Provider, Wire};
use crate::sse::Decoder;
use crate::types::{Delta, ModelRequest};
use crate::wire;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AnthropicEndpoint {
    Models,
    Messages,
    MessagesManaged,
}

fn anthropic_version(host: &str, key: Option<&Key>) -> &'static str {
    if key.is_some_and(Key::is_anthropic_oauth) {
        return "2023-06-01";
    }
    let host = host.split(':').next().unwrap_or(host);
    if host == "anthropic.com" || host.ends_with(".anthropic.com") {
        "2026-10-21"
    } else {
        "2023-06-01"
    }
}

pub(crate) fn anthropic_headers(
    mut rb: reqwest::RequestBuilder,
    host: &str,
    key: Option<&Key>,
    endpoint: AnthropicEndpoint,
) -> reqwest::RequestBuilder {
    let oauth = key.is_some_and(Key::is_anthropic_oauth);
    rb = rb
        .header("anthropic-version", anthropic_version(host, key))
        .header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")));
    let mut betas: Vec<&'static str> = Vec::new();
    if oauth {
        betas.push("oauth-2025-04-20");
        if matches!(
            endpoint,
            AnthropicEndpoint::Messages | AnthropicEndpoint::MessagesManaged
        ) {
            betas.push("interleaved-thinking-2025-05-14");
            betas.push("fine-grained-tool-streaming-2025-05-14");
        }
    }
    if endpoint == AnthropicEndpoint::MessagesManaged {
        betas.push("context-management-2025-06-27");
    }
    if !betas.is_empty() {
        rb = rb.header("anthropic-beta", betas.join(","));
    }
    rb
}

pub type DeltaStream = Pin<Box<dyn Stream<Item = Result<Delta, Error>> + Send>>;

type Body = Pin<Box<dyn Stream<Item = reqwest::Result<Bytes>> + Send>>;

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

pub fn http_client() -> Result<reqwest::Client, Error> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let base = || reqwest::Client::builder().connect_timeout(Duration::from_secs(30));
    #[cfg(target_os = "android")]
    {
        return Ok(base()
            .tls_backend_preconfigured(webpki_tls_config())
            .build()?);
    }
    #[cfg(not(target_os = "android"))]
    {
        match base().build() {
            Ok(client) => Ok(client),
            Err(_) => Ok(base()
                .tls_backend_preconfigured(webpki_tls_config())
                .build()?),
        }
    }
}

pub async fn stream(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    req: &ModelRequest,
    idle: Duration,
) -> Result<DeltaStream, Error> {
    let by_default = provider.defaults_to_responses(&req.model);
    let wire = if key.is_some_and(Key::is_google_oauth) {
        Wire::GoogleInteractions
    } else {
        provider.wire_of(&req.model)
    };
    let res = open(http, provider, key, req, idle, wire).await;
    match res {
        Err(Error::Http { status, body, .. }) if by_default && lacks_responses(status, &body) => {
            let res = open(http, provider, key, req, idle, Wire::OpenaiChat).await;
            if res.is_ok() {
                provider.lacks_responses();
            }
            res
        }
        res => res,
    }
}

fn lacks_responses(status: u16, body: &str) -> bool {
    let body = body.to_lowercase();
    let at = ["endpoint", "route", "url", "path"]
        .iter()
        .any(|w| body.contains(w));
    let no = [
        "not supported",
        "unsupported",
        "not found",
        "unknown",
        "no route",
        "not implemented",
        "does not exist",
    ]
    .iter()
    .any(|w| body.contains(w));
    matches!(status, 404 | 405) || (status == 400 && at && no)
}

async fn open(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    req: &ModelRequest,
    idle: Duration,
    kind: Wire,
) -> Result<DeltaStream, Error> {
    let started = Instant::now();
    log::debug!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.request", "wire": format!("{kind:?}"), "idle_ms": idle.as_millis()}));
    let (path, mut body) = wire::body(kind, provider.reasoning.style, req);
    if kind == Wire::OpenaiResponses
        && (provider.auth == Auth::ChatGpt || !provider.levels(&req.model).efforts.is_empty())
        && let Some(b) = body.as_object_mut()
    {
        b.entry("reasoning")
            .or_insert_with(|| json!({"summary": "auto"}));
        b.entry("include")
            .or_insert_with(|| json!(["reasoning.encrypted_content"]));
    }
    if provider.auth == Auth::ChatGpt
        && let Some(b) = body.as_object_mut()
    {
        b.remove("max_output_tokens");
    }
    let url = if kind == Wire::Gemini {
        endpoint_url_with_query(&provider.base_url, &path, &[("alt", "sse")])
    } else {
        endpoint_url(&provider.base_url, &path)
    };
    let mut rb = http
        .post(url)
        .header("accept", "text/event-stream")
        .json(&body);
    if kind == Wire::Anthropic {
        let host = url::Url::parse(&provider.base_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned))
            .unwrap_or_default();
        let endpoint = if body.get("context_management").is_some() {
            AnthropicEndpoint::MessagesManaged
        } else {
            AnthropicEndpoint::Messages
        };
        rb = anthropic_headers(rb, &host, key, endpoint);
    } else if kind == Wire::GoogleInteractions {
        rb = rb.header("user-agent", concat!("plasma/", env!("CARGO_PKG_VERSION")));
    }
    rb = authorize(rb, provider, key, kind);
    let res = match tokio::time::timeout(idle, rb.send()).await {
        Ok(Ok(res)) => res,
        Ok(Err(e)) => {
            log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.open_failed", "kind": "transport", "elapsed_ms": started.elapsed().as_millis()}));
            return Err(e.into());
        }
        Err(_) => {
            log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.open_failed", "kind": "timeout", "elapsed_ms": started.elapsed().as_millis()}));
            return Err(Error::Timeout(idle));
        }
    };
    log::debug!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.response", "status": res.status().as_u16(), "elapsed_ms": started.elapsed().as_millis()}));
    if !res.status().is_success() {
        let status = res.status().as_u16();
        log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.http_error", "status": status}));
        let now = SystemTime::now();
        let retry_after = parse_retry_after(res.headers(), now);
        let headers = res.headers().clone();
        let raw_body = read_capped_text(res, 8000, 2000, idle).await;
        if let Some(limit) = crate::error::plan_limit(status, &headers, &raw_body, now) {
            return Err(limit);
        }
        if kind == Wire::GoogleInteractions {
            let body = wire::google_interactions::classify_http_error(
                status,
                retry_after,
                &raw_body,
                &req.model,
            );
            if wire::google_interactions::is_non_retryable_quota_body(&body) {
                return Err(Error::PlanLimit(body));
            }
            if matches!(status, 401..=403) {
                return Err(Error::Auth(body));
            }
            return Err(Error::Http {
                status,
                body,
                retry_after,
            });
        }
        if kind == Wire::Gemini {
            return Err(wire::gemini::http_error(status, retry_after, raw_body));
        }
        return Err(Error::Http {
            status,
            body: raw_body,
            retry_after,
        });
    }
    let run = Run {
        body: Box::pin(res.bytes_stream()),
        sse: Decoder::default(),
        wire: wire::State::new(kind),
        out: VecDeque::new(),
        err: None,
        idle,
        deadline: Instant::now() + idle,
        done: false,
        started,
    };
    Ok(Box::pin(futures_util::stream::unfold(run, next)))
}

pub(crate) fn authorize(
    mut rb: reqwest::RequestBuilder,
    provider: &Provider,
    key: Option<&Key>,
    wire: Wire,
) -> reqwest::RequestBuilder {
    if let Some(k) = key {
        rb = match &provider.auth {
            Auth::ChatGpt => {
                let rb = rb
                    .bearer_auth(&k.secret)
                    .header("originator", "opencode")
                    .header("x-codex-beta-features", "remote_compaction_v2");
                match &k.account {
                    Some(a) => rb.header("chatgpt-account-id", a.as_str()),
                    None => rb,
                }
            }
            Auth::Anthropic => {
                if k.is_anthropic_oauth() {
                    rb.bearer_auth(&k.secret)
                } else {
                    rb.header("x-api-key", k.secret.as_str())
                }
            }
            Auth::Key {
                header: Some(h), ..
            } => rb.header(h.as_str(), k.secret.as_str()),
            Auth::Key { header: None, .. } if wire == Wire::Anthropic => {
                if k.is_anthropic_oauth() {
                    rb.bearer_auth(&k.secret)
                } else {
                    rb.header("x-api-key", k.secret.as_str())
                }
            }
            Auth::Key { header: None, .. } if wire == Wire::Gemini => {
                rb.header("x-goog-api-key", k.secret.as_str())
            }
            Auth::Google { .. } if !k.is_google_oauth() => {
                rb.header("x-goog-api-key", k.secret.as_str())
            }
            _ => rb.bearer_auth(&k.secret),
        };
    }
    for (k, v) in &provider.headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    rb
}

pub(crate) async fn read_capped_text(
    res: reqwest::Response,
    byte_limit: usize,
    char_limit: usize,
    timeout: Duration,
) -> String {
    let mut chunks = res.bytes_stream();
    let mut bytes = Vec::new();
    let deadline = Instant::now() + timeout;
    while bytes.len() < byte_limit {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Ok(Some(Ok(chunk))) = tokio::time::timeout(remaining, chunks.next()).await else {
            break;
        };
        let len = chunk.len().min(byte_limit - bytes.len());
        bytes.extend_from_slice(&chunk[..len]);
    }
    String::from_utf8_lossy(&bytes)
        .chars()
        .take(char_limit)
        .collect()
}

pub(crate) fn endpoint_url(base_url: &str, path: &str) -> String {
    endpoint_url_with_query(base_url, path, &[])
}

pub(crate) fn endpoint_url_with_query(
    base_url: &str,
    path: &str,
    query: &[(&str, &str)],
) -> String {
    if let Ok(mut url) = url::Url::parse(base_url) {
        let joined = format!("{}{path}", url.path().trim_end_matches('/'));
        url.set_path(&joined);
        if !query.is_empty() {
            url.query_pairs_mut().extend_pairs(query.iter().copied());
        }
        url.into()
    } else {
        let mut out = format!("{}{path}", base_url.trim_end_matches('/'));
        if !query.is_empty() {
            let encoded = url::form_urlencoded::Serializer::new(String::new())
                .extend_pairs(query.iter().copied())
                .finish();
            out.push(if out.contains('?') { '&' } else { '?' });
            out.push_str(&encoded);
        }
        out
    }
}

pub(crate) fn root_url(base_url: &str, suffixes: &[&str], path: &str) -> String {
    let strip = |mut p: &str| {
        p = p.trim_end_matches('/');
        for suffix in suffixes {
            if let Some(stripped) = p.strip_suffix(suffix) {
                p = stripped;
            }
        }
        format!("{p}{path}")
    };
    if let Ok(mut url) = url::Url::parse(base_url) {
        let joined = strip(url.path());
        url.set_path(&joined);
        url.into()
    } else {
        strip(base_url)
    }
}

fn parse_retry_after(headers: &reqwest::header::HeaderMap, now: SystemTime) -> Option<Duration> {
    if let Some(ms) = headers
        .get("retry-after-ms")
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
    {
        if let Ok(n) = ms.parse::<u64>() {
            return Some(Duration::from_millis(n));
        }
        if let Ok(f) = ms.parse::<f64>()
            && let Ok(d) = Duration::try_from_secs_f64(f / 1000.0)
        {
            return Some(d);
        }
    }
    let raw = headers.get("retry-after")?.to_str().ok()?.trim();
    if let Ok(n) = raw.parse::<u64>() {
        return Some(Duration::from_secs(n));
    }
    if let Ok(f) = raw.parse::<f64>()
        && let Ok(d) = Duration::try_from_secs_f64(f)
    {
        return Some(d);
    }
    let target = parse_http_date(raw)?;
    Some(target.duration_since(now).unwrap_or(Duration::ZERO))
}

pub(crate) fn parse_http_date(s: &str) -> Option<SystemTime> {
    let parts: Vec<&str> = s.split_ascii_whitespace().collect();
    let (year, month, day, time) = match parts.as_slice() {
        [day_name, day, mon, year, time, "GMT"] if day_name.ends_with(',') => (
            year.parse::<i64>().ok()?,
            parse_month(mon)?,
            day.parse::<u32>().ok()?,
            *time,
        ),
        [day_name, date, time, "GMT"] if day_name.ends_with(',') => {
            let mut it = date.split('-');
            let day = it.next()?.parse::<u32>().ok()?;
            let mon = parse_month(it.next()?)?;
            let yy = it.next()?.parse::<i64>().ok()?;
            if it.next().is_some() || !(0..=99).contains(&yy) {
                return None;
            }
            let year = if yy >= 70 { 1900 + yy } else { 2000 + yy };
            (year, mon, day, *time)
        }
        [_, mon, day, time, year] => (
            year.parse::<i64>().ok()?,
            parse_month(mon)?,
            day.parse::<u32>().ok()?,
            *time,
        ),
        _ => return None,
    };
    if !(1970..=9999).contains(&year) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let mut hms = time.split(':');
    let hour = hms.next()?.parse::<u32>().ok()?;
    let min = hms.next()?.parse::<u32>().ok()?;
    let sec = hms.next()?.parse::<u32>().ok()?;
    if hms.next().is_some() || hour > 23 || min > 59 || sec > 60 {
        return None;
    }
    let days = u64::try_from(days_from_civil(year, month, day)).ok()?;
    let secs = days
        .checked_mul(86_400)?
        .checked_add(u64::from(hour) * 3600 + u64::from(min) * 60 + u64::from(sec))?;
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

fn parse_month(s: &str) -> Option<u32> {
    match s {
        "Jan" => Some(1),
        "Feb" => Some(2),
        "Mar" => Some(3),
        "Apr" => Some(4),
        "May" => Some(5),
        "Jun" => Some(6),
        "Jul" => Some(7),
        "Aug" => Some(8),
        "Sep" => Some(9),
        "Oct" => Some(10),
        "Nov" => Some(11),
        "Dec" => Some(12),
        _ => None,
    }
}

fn days_in_month(year: i64, month: u32) -> u32 {
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => 0,
    }
}

fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = year - i64::from(month <= 2);
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

struct Run {
    body: Body,
    sse: Decoder,
    wire: wire::State,
    out: VecDeque<Delta>,
    err: Option<Error>,
    idle: Duration,
    deadline: Instant,
    done: bool,
    started: Instant,
}

async fn next(mut run: Run) -> Option<(Result<Delta, Error>, Run)> {
    loop {
        if let Some(d) = run.out.pop_front() {
            return Some((Ok(d), run));
        }
        if let Some(err) = run.err.take() {
            return Some((Err(err), run));
        }
        if run.done {
            log::debug!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.stream_finished", "elapsed_ms": run.started.elapsed().as_millis()}));
            return None;
        }
        if let Err(err) = run.pull().await {
            let kind = match &err {
                Error::Timeout(_) => "timeout",
                Error::Transport(_) => "transport",
                Error::Request(_) => "request",
                Error::Decode(_) => "decode",
                Error::Provider(_) => "provider",
                Error::Overloaded(_) => "overloaded",
                Error::Truncated => "truncated",
                _ => "other",
            };
            log::warn!(target: "plasma_provider::diagnostics", "{}", json!({"event": "provider.stream_failed", "kind": kind, "elapsed_ms": run.started.elapsed().as_millis()}));
            run.done = true;
            run.err = Some(err);
        }
    }
}

impl Run {
    async fn pull(&mut self) -> Result<(), Error> {
        let now = Instant::now();
        if now >= self.deadline {
            return Err(Error::Timeout(self.idle));
        }
        let remaining = self.deadline.saturating_duration_since(now);
        let chunk = tokio::time::timeout(remaining, self.body.next())
            .await
            .map_err(|_| Error::Timeout(self.idle))?;
        let Some(chunk) = chunk else {
            self.done = true;
            self.deadline = Instant::now() + self.idle;
            if let Some(f) = self.sse.finish() {
                match self.wire.frame(&f, &mut self.out) {
                    Ok(true) => return Ok(()),
                    Ok(false) => {}
                    Err(Error::Decode(_)) => return Err(Error::Truncated),
                    Err(e) => return Err(e),
                }
            }
            return self.wire.eof(&mut self.out);
        };
        let before = self.out.len();
        for f in self.sse.push(&chunk?)? {
            if self.wire.frame(&f, &mut self.out)? {
                self.done = true;
                break;
            }
        }
        if self.out.len() > before || self.done {
            self.deadline = Instant::now() + self.idle;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use reqwest::header::{HeaderMap, HeaderName, HeaderValue};

    use super::*;

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (k, v) in pairs {
            if let (Ok(name), Ok(val)) = (
                HeaderName::from_bytes(k.as_bytes()),
                HeaderValue::from_str(v),
            ) {
                map.insert(name, val);
            }
        }
        map
    }

    #[test]
    fn endpoint_url_trims_trailing_slashes_and_preserves_query() {
        assert_eq!(
            endpoint_url("https://api.openai.com/v1/", "/responses"),
            "https://api.openai.com/v1/responses"
        );
        assert_eq!(
            endpoint_url(
                "https://my.openai.azure.com/openai/v1/?api-version=2025-01-01",
                "/chat/completions"
            ),
            "https://my.openai.azure.com/openai/v1/chat/completions?api-version=2025-01-01"
        );
        assert_eq!(
            endpoint_url("http://127.0.0.1:8080", "/messages"),
            "http://127.0.0.1:8080/messages"
        );
    }

    #[test]
    fn retry_after_parses_ms_fractional_seconds_and_http_dates() {
        let now = UNIX_EPOCH + Duration::from_secs(784_111_700);
        assert_eq!(
            parse_retry_after(&headers(&[("retry-after-ms", "1500")]), now),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            parse_retry_after(&headers(&[("retry-after-ms", "250.5")]), now),
            Some(Duration::from_secs_f64(0.2505))
        );
        assert_eq!(
            parse_retry_after(&headers(&[("retry-after", "1.5")]), now),
            Some(Duration::from_millis(1500))
        );
        assert_eq!(
            parse_retry_after(
                &headers(&[("retry-after", "Sun, 06 Nov 1994 08:49:37 GMT")]),
                now
            ),
            Some(Duration::from_secs(77))
        );
        assert_eq!(
            parse_retry_after(
                &headers(&[("retry-after", "Sunday, 06-Nov-94 08:49:37 GMT")]),
                now
            ),
            Some(Duration::from_secs(77))
        );
        assert_eq!(
            parse_retry_after(
                &headers(&[("retry-after", "Sun Nov  6 08:49:37 1994")]),
                now
            ),
            Some(Duration::from_secs(77))
        );
        let later = UNIX_EPOCH + Duration::from_secs(784_111_800);
        assert_eq!(
            parse_retry_after(
                &headers(&[("retry-after", "Sun, 06 Nov 1994 08:49:37 GMT")]),
                later
            ),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_retry_after(&headers(&[("retry-after", "-5")]), now),
            None
        );
        assert_eq!(
            parse_retry_after(&headers(&[("retry-after", "NaN")]), now),
            None
        );
        assert_eq!(
            parse_retry_after(&headers(&[("retry-after", "bogus")]), now),
            None
        );
    }
}
