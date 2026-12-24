mod anthropic;
mod chat;
mod common;
mod responses;
mod stop;

use std::convert::Infallible;
use std::future::ready;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::pin::pin;
use std::str::FromStr;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use futures_util::StreamExt;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Full, LengthLimitError, Limited, StreamBody};
use hyper::body::{Frame, Incoming};
use hyper::header::{
    ALLOW, AUTHORIZATION, CONTENT_TYPE, HOST, HeaderMap, HeaderValue, ORIGIN, RETRY_AFTER,
};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response};
use hyper_util::rt::{TokioIo, TokioTimer};
use plasma_provider::{Delta, Effort, Error, ModelRequest, Provider, Wire};
use serde_json::Value;
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, mpsc};
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

use crate::common::{
    Encoder, Inbound, ModelEntry, Reply, drop_reasoning, openai_error, openai_models,
};
use crate::stop::StopStream;

const MAX_BODY: usize = 32 * 1024 * 1024;
const MAX_CONNS: usize = 256;
const IDLE: Duration = Duration::from_secs(120);
const HEADER_TIMEOUT: Duration = Duration::from_secs(30);
const BODY_TIMEOUT: Duration = Duration::from_secs(30);
const DRAIN_TIMEOUT: Duration = Duration::from_secs(2);
const KEEPALIVE: Duration = Duration::from_secs(15);

type Body = UnsyncBoxBody<Bytes, Infallible>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Api {
    #[default]
    OpenaiChat,
    Anthropic,
    OpenaiResponses,
}

impl FromStr for Api {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        match s {
            "openai-chat" => Ok(Self::OpenaiChat),
            "anthropic" => Ok(Self::Anthropic),
            "openai-responses" => Ok(Self::OpenaiResponses),
            other => Err(format!(
                "unknown --api `{other}`: expected openai-chat, anthropic or openai-responses"
            )),
        }
    }
}

impl Api {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OpenaiChat => "openai-chat",
            Self::Anthropic => "anthropic",
            Self::OpenaiResponses => "openai-responses",
        }
    }

    fn route(self) -> &'static str {
        match self {
            Self::OpenaiChat => chat::ROUTE,
            Self::Anthropic => anthropic::ROUTE,
            Self::OpenaiResponses => responses::ROUTE,
        }
    }

    fn decode(self, body: &Value) -> Result<Inbound, String> {
        match self {
            Self::OpenaiChat => chat::decode(body),
            Self::Anthropic => anthropic::decode(body),
            Self::OpenaiResponses => responses::decode(body),
        }
    }

    fn error(self, status: u16, msg: &str) -> Value {
        match self {
            Self::OpenaiChat | Self::OpenaiResponses => openai_error(status, msg),
            Self::Anthropic => anthropic::error(status, msg),
        }
    }

    fn models(self, list: &[ModelEntry]) -> Value {
        match self {
            Self::OpenaiChat | Self::OpenaiResponses => openai_models(list),
            Self::Anthropic => anthropic::models(list),
        }
    }

    fn reply(self, model: &str, r: &Reply) -> Value {
        match self {
            Self::OpenaiChat => chat::reply(model, r),
            Self::Anthropic => anthropic::reply(model, r),
            Self::OpenaiResponses => responses::reply(model, r),
        }
    }

    fn replays_reasoning(self, wire: Wire) -> bool {
        matches!(
            (self, wire),
            (Self::Anthropic, Wire::Anthropic) | (Self::OpenaiResponses, Wire::OpenaiResponses)
        )
    }

    fn returns_signatures(self, wire: Wire) -> bool {
        self.replays_reasoning(wire) || (self, wire) == (Self::Anthropic, Wire::OpenaiChat)
    }

    fn encoder(self, model: &str, include_usage: bool) -> Encoder {
        match self {
            Self::OpenaiChat => Encoder::Chat(chat::Enc::new(model, include_usage)),
            Self::Anthropic => Encoder::Anthropic(anthropic::Enc::new(model)),
            Self::OpenaiResponses => Encoder::Responses(responses::Enc::new(model)),
        }
    }
}

pub struct Config {
    pub api: Api,
    pub host: IpAddr,
    pub port: u16,
    pub key: Option<String>,
    pub providers: Vec<Provider>,
    pub cred_dir: PathBuf,
    pub discovery_dir: Option<PathBuf>,
    pub default_model: Option<String>,
}

struct Gateway {
    api: Api,
    providers: Vec<Provider>,
    cred_dir: PathBuf,
    key: Option<String>,
    default_model: Option<String>,
    http: reqwest::Client,
}

fn validate_key(key: &Option<String>) -> Result<(), String> {
    if let Some(k) = key
        && (k.trim().is_empty() || k.bytes().any(|b| b.is_ascii_control()))
    {
        return Err("API key must be non-empty and must not contain control characters".into());
    }
    Ok(())
}

fn require_key_for_host(host: IpAddr, key: &Option<String>) -> Result<(), String> {
    if !host.is_loopback() && key.is_none() {
        return Err(format!(
            "refusing to listen on {host} without --key or PLASMA_GATEWAY_KEY: only loopback addresses may run open"
        ));
    }
    Ok(())
}

pub async fn serve(cfg: Config, cancel: CancellationToken) -> Result<(), String> {
    validate_key(&cfg.key)?;
    require_key_for_host(cfg.host, &cfg.key)?;
    let addr = SocketAddr::new(cfg.host, cfg.port);
    let listener = TcpListener::bind(addr)
        .await
        .map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    eprintln!(
        "plasma gateway ({}) listening on http://{bound}/v1",
        cfg.api.as_str()
    );
    serve_on(listener, cfg, cancel).await
}

pub async fn serve_on(
    listener: TcpListener,
    cfg: Config,
    cancel: CancellationToken,
) -> Result<(), String> {
    validate_key(&cfg.key)?;
    let bound = listener.local_addr().map_err(|e| e.to_string())?;
    require_key_for_host(bound.ip(), &cfg.key)?;
    let http = plasma_provider::http_client().map_err(|e| e.to_string())?;
    let mut discovery_tasks = Vec::new();
    if let Some(dir) = &cfg.discovery_dir {
        for provider in &cfg.providers {
            let fresh = plasma_provider::saved(dir, provider);
            if !fresh && provider.has_credentials(&cfg.cred_dir) {
                let (http, provider, cred, dir, cancel) = (
                    http.clone(),
                    provider.clone(),
                    cfg.cred_dir.clone(),
                    dir.clone(),
                    cancel.clone(),
                );
                discovery_tasks.push(tokio::spawn(async move {
                    let Ok(key) = plasma_provider::key(&provider, &cred) else {
                        return;
                    };
                    tokio::select! {
                        () = cancel.cancelled() => {}
                        _ = tokio::time::timeout(
                            Duration::from_secs(10),
                            plasma_provider::discover(&http, &provider, key.as_ref(), Some(&dir)),
                        ) => {}
                    }
                }));
            }
        }
    }
    let gateway = Arc::new(Gateway {
        api: cfg.api,
        providers: cfg.providers,
        cred_dir: cfg.cred_dir,
        key: cfg.key,
        default_model: cfg.default_model,
        http,
    });
    let slots = Arc::new(Semaphore::new(MAX_CONNS));
    let mut conns = JoinSet::new();
    loop {
        while conns.try_join_next().is_some() {}
        let permit = tokio::select! {
            () = cancel.cancelled() => break,
            permit = Arc::clone(&slots).acquire_owned() => match permit {
                Ok(p) => p,
                Err(_) => break,
            },
        };
        let sock = tokio::select! {
            () = cancel.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok((sock, _)) => sock,
                Err(_) => {
                    drop(permit);
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    continue;
                }
            },
        };
        let gateway = Arc::clone(&gateway);
        let cancel = cancel.clone();
        conns.spawn(async move {
            let _permit = permit;
            let req_cancel = cancel.clone();
            let svc = service_fn(move |req| {
                let gateway = Arc::clone(&gateway);
                let cancel = req_cancel.clone();
                async move { Ok::<_, Infallible>(gateway.handle(req, &cancel).await) }
            });
            let mut conn = pin!(
                http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(HEADER_TIMEOUT)
                    .serve_connection(TokioIo::new(sock), svc)
            );
            tokio::select! {
                _ = &mut conn => {}
                () = cancel.cancelled() => {
                    conn.as_mut().graceful_shutdown();
                    let _ = tokio::time::timeout(DRAIN_TIMEOUT, &mut conn).await;
                }
            }
        });
    }
    for task in discovery_tasks {
        task.abort();
    }
    let _ = tokio::time::timeout(DRAIN_TIMEOUT, async {
        while conns.join_next().await.is_some() {}
    })
    .await;
    conns.abort_all();
    Ok(())
}

fn body_of(text: String) -> Body {
    Full::new(Bytes::from(text)).boxed_unsync()
}

fn json_response(status: u16, v: &Value) -> Response<Body> {
    let mut res = Response::new(body_of(v.to_string()));
    *res.status_mut() =
        hyper::StatusCode::from_u16(status).unwrap_or(hyper::StatusCode::BAD_GATEWAY);
    res.headers_mut()
        .insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
    res
}

fn sse_response(body: Body) -> Response<Body> {
    let mut res = Response::new(body);
    let h = res.headers_mut();
    h.insert(CONTENT_TYPE, HeaderValue::from_static("text/event-stream"));
    h.insert(
        hyper::header::CACHE_CONTROL,
        HeaderValue::from_static("no-cache"),
    );
    res
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_loopback_host(host: &str) -> bool {
    let name = if let Some(rest) = host.strip_prefix('[') {
        match rest.split_once(']') {
            Some((ip, tail)) if tail.is_empty() || tail.starts_with(':') => ip,
            _ => return false,
        }
    } else if host.matches(':').count() == 1 {
        host.split_once(':').map_or(host, |(h, _)| h)
    } else {
        host
    };
    if name.eq_ignore_ascii_case("localhost") {
        return true;
    }
    name.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_json_content_type(h: &HeaderMap) -> bool {
    h.get(CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
}

fn status_of(e: &Error, api: Api) -> u16 {
    match e {
        Error::Http {
            status: 401 | 403, ..
        } => 502,
        Error::Http { status, .. } if (400..600).contains(status) => *status,
        Error::Timeout(_) => 504,
        Error::Overloaded(msg) => {
            let lower = msg.to_ascii_lowercase();
            if lower.contains("rate_limit")
                || lower.contains("429")
                || lower.contains("resource_exhausted")
            {
                429
            } else if api == Api::Anthropic {
                529
            } else {
                503
            }
        }
        Error::MissingKey { .. } => 503,
        Error::Auth(_) | Error::Config { .. } | Error::Request(_) => 500,
        _ => 502,
    }
}

fn error_message(e: &Error) -> String {
    match e {
        Error::Auth(msg) if msg.contains('/') || msg.contains('\\') => {
            "upstream authentication failed".into()
        }
        Error::Config { msg, .. } => format!("invalid provider configuration: {msg}"),
        Error::Http {
            status: status @ (401 | 403),
            body,
            ..
        } => format!("upstream provider rejected credentials (HTTP {status}): {body}"),
        other => other.to_string(),
    }
}

fn validate_model_id(model: &str) -> Result<(), (u16, String)> {
    if model.is_empty() {
        return Err((400, "model id must not be empty".into()));
    }
    if model
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
    {
        return Err((400, format!("invalid model id `{model}`")));
    }
    if model.split('/').any(|seg| seg == "." || seg == "..") {
        return Err((400, format!("invalid model id `{model}`")));
    }
    Ok(())
}

struct Resolved<'a> {
    provider: &'a Provider,
    model: String,
    request_effort: Option<String>,
    default_effort: Option<String>,
}

impl Gateway {
    fn failure(&self, status: u16, msg: &str) -> Response<Body> {
        json_response(status, &self.api.error(status, msg))
    }

    fn provider_failure(&self, e: &Error) -> Response<Body> {
        let mut res = self.failure(status_of(e, self.api), &error_message(e));
        if let Error::Http {
            retry_after: Some(d),
            ..
        } = e
        {
            let secs = d.as_secs() + u64::from(d.subsec_nanos() > 0);
            res.headers_mut().insert(RETRY_AFTER, secs.into());
        }
        res
    }

    fn method_not_allowed(
        &self,
        allow: &'static str,
        method: &Method,
        path: &str,
    ) -> Response<Body> {
        let mut res = self.failure(405, &format!("method {method} not allowed for {path}"));
        res.headers_mut()
            .insert(ALLOW, HeaderValue::from_static(allow));
        res
    }

    fn authorized(&self, h: &HeaderMap) -> bool {
        let Some(key) = &self.key else { return true };
        let key_bytes = key.as_bytes();
        let bearer = h
            .get_all(AUTHORIZATION)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|v| v.split_once(' '))
            .filter(|(scheme, _)| scheme.eq_ignore_ascii_case("bearer"))
            .any(|(_, token)| constant_time_eq(token.as_bytes(), key_bytes));
        let header = h
            .get_all("x-api-key")
            .iter()
            .filter_map(|v| v.to_str().ok())
            .any(|token| constant_time_eq(token.as_bytes(), key_bytes));
        bearer || header
    }

    fn loopback_guard(&self, h: &HeaderMap) -> Result<(), &'static str> {
        if self.key.is_some() {
            return Ok(());
        }
        if h.contains_key(ORIGIN) {
            return Err("cross-origin requests require an API key");
        }
        if let Some(host) = h.get(HOST) {
            let Ok(host) = host.to_str() else {
                return Err("invalid Host header");
            };
            if !is_loopback_host(host.trim()) {
                return Err("non-loopback Host header requires an API key");
            }
        }
        Ok(())
    }

    async fn handle(&self, req: Request<Incoming>, cancel: &CancellationToken) -> Response<Body> {
        if !self.authorized(req.headers()) {
            return self.failure(401, "invalid or missing API key");
        }
        if let Err(msg) = self.loopback_guard(req.headers()) {
            return self.failure(403, msg);
        }
        let raw_path = req.uri().path();
        let trimmed = raw_path.trim_end_matches('/');
        let path = if trimmed.is_empty() { "/" } else { trimmed };
        if path == "/v1/models" {
            if req.method() == Method::GET {
                return self.models();
            }
            return self.method_not_allowed("GET", req.method(), path);
        }
        if path == self.api.route() {
            if req.method() != Method::POST {
                return self.method_not_allowed("POST", req.method(), path);
            }
            if !is_json_content_type(req.headers()) {
                return self.failure(415, "`Content-Type` must be `application/json`");
            }
            let body = tokio::select! {
                () = cancel.cancelled() => return self.failure(503, "server shutting down"),
                res = tokio::time::timeout(
                    BODY_TIMEOUT,
                    Limited::new(req.into_body(), MAX_BODY).collect(),
                ) => match res {
                    Ok(Ok(b)) => b.to_bytes(),
                    Ok(Err(e)) if e.downcast_ref::<LengthLimitError>().is_some() => {
                        return self.failure(413, "request body exceeds maximum size");
                    }
                    Ok(Err(_)) => return self.failure(400, "failed to read request body"),
                    Err(_) => return self.failure(408, "timed out reading request body"),
                },
            };
            return self.complete(&body, cancel).await;
        }
        self.failure(404, &format!("no route for {} {path}", req.method()))
    }

    fn models(&self) -> Response<Body> {
        let list: Vec<ModelEntry> = self
            .providers
            .iter()
            .filter(|p| p.has_credentials(&self.cred_dir))
            .flat_map(|p| {
                p.model_ids().into_iter().map(|m| ModelEntry {
                    id: format!("{}/{m}", p.name),
                    owner: p.name.clone(),
                })
            })
            .collect();
        json_response(200, &self.api.models(&list))
    }

    fn resolve(&self, requested: &str) -> Result<Resolved<'_>, (u16, String)> {
        let (name, from_default) = if requested.is_empty() {
            match self.default_model.as_deref() {
                Some(m) if !m.is_empty() => (m, true),
                _ => return Err((400, "`model` is required".into())),
            }
        } else {
            (requested, false)
        };
        let (base, suffix) = match name.rsplit_once('#') {
            Some((b, e)) => (b, Some(e.to_owned())),
            None => (name, None),
        };
        let (request_effort, default_effort) = if from_default {
            (None, suffix)
        } else {
            (suffix, None)
        };
        if let Some((p, m)) = base.split_once('/') {
            validate_model_id(m)?;
            if let Some(provider) = self.providers.iter().find(|x| x.name == p) {
                return Ok(Resolved {
                    provider,
                    model: m.to_owned(),
                    request_effort,
                    default_effort,
                });
            }
            return Err((
                404,
                format!("model `{name}` not found: use <provider>/<model>[#effort]"),
            ));
        }
        validate_model_id(base)?;
        let mut found = self.providers.iter().filter(|p| {
            p.has_credentials(&self.cred_dir) && p.model_ids().iter().any(|m| m == base)
        });
        match (found.next(), found.next()) {
            (Some(provider), None) => Ok(Resolved {
                provider,
                model: base.to_owned(),
                request_effort,
                default_effort,
            }),
            (Some(_), Some(_)) => Err((
                400,
                format!("model `{base}` is offered by several providers: use <provider>/{base}"),
            )),
            _ => Err((
                404,
                format!("model `{name}` not found: use <provider>/<model>[#effort]"),
            )),
        }
    }

    async fn complete(&self, body: &[u8], cancel: &CancellationToken) -> Response<Body> {
        let v: Value = match serde_json::from_slice(body) {
            Ok(v) => v,
            Err(e) => return self.failure(400, &format!("invalid JSON: {e}")),
        };
        let inbound = match self.api.decode(&v) {
            Ok(i) => i,
            Err(e) => return self.failure(400, &e),
        };
        let resolved = match self.resolve(&inbound.model) {
            Ok(r) => r,
            Err((status, e)) => return self.failure(status, &e),
        };
        let levels = resolved.provider.levels(&resolved.model);
        let requested_effort = resolved
            .request_effort
            .or(inbound.effort)
            .or(resolved.default_effort);
        let (want, disable_thinking) = match requested_effort {
            Some(label) => match label.parse::<Effort>() {
                Ok(e) => {
                    let disable =
                        e.is_none() && !levels.mandatory && !levels.efforts.contains(&Effort::NONE);
                    (e, disable)
                }
                Err(e) => return self.failure(400, &e),
            },
            None => (levels.default.unwrap_or(Effort::NONE), false),
        };
        let shown = format!("{}/{}", resolved.provider.name, resolved.model);
        let wire = resolved.provider.wire_of(&resolved.model);
        let messages = if self.api.replays_reasoning(wire) {
            inbound.messages
        } else {
            drop_reasoning(inbound.messages)
        };
        let mut req = ModelRequest {
            model: resolved.model,
            system: inbound.system,
            messages,
            tools: inbound.tools,
            max_tokens: None,
            effort: None,
            budget: None,
            clear: None,
            cache_key: None,
        };
        resolved.provider.tune(&mut req, &want);
        if disable_thinking {
            req.effort = None;
            req.budget = None;
        }
        if let Some(cap) = inbound.max_tokens {
            req.max_tokens = Some(cap);
            if let Some(budget) = req.budget
                && budget > 0
            {
                let min = if wire == Wire::Gemini { 512 } else { 1024 };
                let clamped = budget.min(cap.saturating_sub(1024));
                req.budget = (clamped >= min).then_some(clamped);
            }
        }
        let key = match plasma_provider::key(resolved.provider, &self.cred_dir) {
            Ok(k) => k,
            Err(e) => return self.provider_failure(&e),
        };
        let upstream = tokio::select! {
            () = cancel.cancelled() => return self.failure(503, "server shutting down"),
            res = plasma_provider::stream(&self.http, resolved.provider, key.as_ref(), &req, IDLE) => match res {
                Ok(s) => s,
                Err(e) => return self.provider_failure(&e),
            },
        };
        let signed = self.api.returns_signatures(wire);
        let upstream = upstream.filter(move |d| {
            let signature = matches!(d, Ok(Delta::Signature(_) | Delta::Redacted(_)));
            ready(signed || !signature)
        });
        let mut upstream = StopStream::new(upstream, inbound.stop);
        if !inbound.stream {
            let mut reply = Reply::new();
            loop {
                let item = tokio::select! {
                    () = cancel.cancelled() => return self.failure(503, "server shutting down"),
                    next = upstream.next() => next,
                };
                match item {
                    Some(Ok(d)) => reply.push(d),
                    Some(Err(e)) => return self.provider_failure(&e),
                    None => break,
                }
            }
            return json_response(200, &self.api.reply(&shown, &reply));
        }
        let mut enc = self.api.encoder(&shown, inbound.include_usage);
        let mut idle = pin!(tokio::time::sleep(KEEPALIVE));
        let first = loop {
            let item = tokio::select! {
                () = cancel.cancelled() => return self.failure(503, "server shutting down"),
                () = &mut idle => break enc.keepalive(),
                next = upstream.next() => next,
            };
            match item {
                Some(Ok(d)) => {
                    let chunk = enc.delta(d);
                    if !chunk.is_empty() {
                        break chunk;
                    }
                }
                Some(Err(e)) => return self.provider_failure(&e),
                None => return sse_response(body_of(enc.end())),
            }
        };
        let api = self.api;
        let (tx, rx) = mpsc::channel::<Bytes>(16);
        let cancel = cancel.clone();
        tokio::spawn(async move {
            let sent = tokio::select! {
                biased;
                () = cancel.cancelled() => false,
                res = tx.send(Bytes::from(first)) => res.is_ok(),
            };
            if !sent {
                return;
            }
            let mut idle = pin!(tokio::time::sleep(KEEPALIVE));
            loop {
                let next = tokio::select! {
                    biased;
                    () = cancel.cancelled() => return,
                    () = tx.closed() => return,
                    () = &mut idle => None,
                    next = upstream.next() => Some(next),
                };
                let (chunk, last) = match next {
                    None => (enc.keepalive(), false),
                    Some(Some(Ok(d))) => (enc.delta(d), false),
                    Some(Some(Err(e))) => (enc.fail(status_of(&e, api), &error_message(&e)), true),
                    Some(None) => (enc.end(), true),
                };
                if !chunk.is_empty() {
                    let sent = tokio::select! {
                        biased;
                        () = cancel.cancelled() => false,
                        res = tx.send(Bytes::from(chunk)) => res.is_ok(),
                    };
                    if !sent {
                        return;
                    }
                    idle.as_mut().reset(tokio::time::Instant::now() + KEEPALIVE);
                }
                if last {
                    return;
                }
            }
        });
        let frames = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv()
                .await
                .map(|b| (Ok::<_, Infallible>(Frame::data(b)), rx))
        });
        sse_response(StreamBody::new(frames).boxed_unsync())
    }
}
