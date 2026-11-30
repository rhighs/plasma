use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permission::check;
use crate::web::{NOTE, net, read, wrap};
use crate::{Ctx, Error, Output, ToolSpec};

const MAX_REPLY: usize = 2 * 1024 * 1024;
const EXA_REPLY: usize = 1024 * 1024;
const EXA_URL: &str = "https://mcp.exa.ai/mcp";
const EXA_TIMEOUT: Duration = Duration::from_secs(20);
const SNIPPET: usize = 200;
const TEXT_CAP: usize = 3000;
const LIMITED: &str = "Exa's free tier is rate limited; set EXA_API_KEY or configure [web.search] with another provider";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Exa,
    Brave,
    Tavily,
    Searxng,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
            Self::Exa => "exa",
            Self::Brave => "brave",
            Self::Tavily => "tavily",
            Self::Searxng => "searxng",
        }
    }
}

#[derive(Clone)]
pub struct Search {
    pub provider: Provider,
    pub key: Option<String>,
    pub url: Option<String>,
}

impl Search {
    pub fn exa(key: Option<String>) -> Self {
        Self {
            provider: Provider::Exa,
            key,
            url: None,
        }
    }
}

impl std::fmt::Debug for Search {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Search")
            .field("provider", &self.provider)
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

pub(crate) fn spec() -> ToolSpec {
    let s = json!({ "type": "string" });
    let list = json!({ "type": "array", "items": s });
    ToolSpec {
        name: "web_search",
        description: "Search the web. Read a result with web_fetch.",
        schema: json!({
            "type": "object",
            "properties": {
                "query": s,
                "max_results": { "type": "integer" },
                "allowed_domains": list,
                "blocked_domains": list,
            },
            "required": ["query"],
        }),
    }
}

#[derive(Deserialize)]
pub(crate) struct SearchArgs {
    query: String,
    max_results: Option<usize>,
    #[serde(default)]
    allowed_domains: Vec<String>,
    #[serde(default)]
    blocked_domains: Vec<String>,
}

struct Hit {
    title: String,
    url: String,
    snippet: String,
}

enum Found {
    Hits(Vec<Hit>),
    Text(String),
}

pub(crate) async fn run(args: SearchArgs, ctx: &Ctx) -> Result<Output, Error> {
    let Some(cfg) = ctx.web.search.clone() else {
        return Err(Error::Unknown("web_search".into()));
    };
    if args.query.trim().is_empty() {
        return Err(Error::Args("query is empty".into()));
    }
    check(ctx, "web_search", cfg.provider.name(), false).await?;
    let exa = cfg.provider == Provider::Exa;
    let want = args
        .max_results
        .unwrap_or(5)
        .clamp(1, if exa { 10 } else { 20 });
    let filtered = !args.allowed_domains.is_empty() || !args.blocked_domains.is_empty();
    let ask = if filtered && cfg.provider != Provider::Tavily {
        20
    } else {
        want
    };
    let (cap, limit) = if exa {
        (EXA_REPLY, ctx.web.timeout.min(EXA_TIMEOUT))
    } else {
        (ctx.web.max_body.min(MAX_REPLY), ctx.web.timeout)
    };
    let call = query(&cfg, &args, ask, cap);
    let found = tokio::select! {
        r = tokio::time::timeout(limit, call) => r.map_err(|_| {
            Error::Failed(format!("search timed out after {}ms", limit.as_millis()))
        })??,
        () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
    };
    let hits = match found {
        Found::Hits(h) => h,
        Found::Text(_) if filtered => Vec::new(),
        Found::Text(t) => {
            let cut: String = t.trim().chars().take(TEXT_CAP).collect();
            return Ok(Output {
                text: format!("{NOTE}\n{}", wrap(&cut)),
                ..Output::default()
            });
        }
    };
    let mut out = String::new();
    let mut n = 0;
    for h in hits {
        if !host_ok(&h.url, &args.allowed_domains, &args.blocked_domains) {
            continue;
        }
        n += 1;
        let snip: String = h.snippet.split_whitespace().collect::<Vec<_>>().join(" ");
        out.push_str(&format!("{n}. {}\n   {}\n", h.title.trim(), h.url));
        if !snip.is_empty() {
            let cut: String = snip.chars().take(SNIPPET).collect();
            let more = if snip.chars().count() > SNIPPET {
                "…"
            } else {
                ""
            };
            out.push_str(&format!("   {cut}{more}\n"));
        }
        if n == want {
            break;
        }
    }
    if n == 0 {
        out.push_str("no results\n");
    }
    Ok(Output {
        text: format!("{NOTE}\n{}", wrap(out.trim_end())),
        ..Output::default()
    })
}

fn host_ok(url: &str, allow: &[String], block: &[String]) -> bool {
    let host = Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_ascii_lowercase))
        .unwrap_or_default();
    let on = |d: &String| {
        let d = d.trim().trim_start_matches('.').to_ascii_lowercase();
        !d.is_empty() && (host == d || host.ends_with(&format!(".{d}")))
    };
    (allow.is_empty() || allow.iter().any(on)) && !block.iter().any(on)
}

async fn query(cfg: &Search, a: &SearchArgs, count: usize, cap: usize) -> Result<Found, Error> {
    let _ = rustls::crypto::ring::default_provider().install_default();
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(net)?;
    let key = cfg.key.as_deref().unwrap_or("");
    let base = |default: &str| {
        Url::parse(cfg.url.as_deref().unwrap_or(default))
            .map_err(|err| Error::Failed(format!("bad search url: {err}")))
    };
    let (req, list, snip) = match cfg.provider {
        Provider::Exa => return exa(&http, cfg, a, count, cap).await,
        Provider::Brave => {
            let mut u = base("https://api.search.brave.com/res/v1/web/search")?;
            u.query_pairs_mut()
                .append_pair("q", &a.query)
                .append_pair("count", &count.to_string());
            let req = http
                .get(u)
                .header("x-subscription-token", key)
                .header("accept", "application/json");
            (req, "/web/results", "description")
        }
        Provider::Tavily => {
            let body = json!({
                "query": a.query,
                "max_results": count,
                "include_domains": a.allowed_domains,
                "exclude_domains": a.blocked_domains,
            });
            let req = http
                .post(base("https://api.tavily.com/search")?)
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(body.to_string());
            (req, "/results", "content")
        }
        Provider::Searxng => {
            let root = cfg.url.as_deref().unwrap_or_default().trim_end_matches('/');
            let mut u = Url::parse(&format!("{root}/search"))
                .map_err(|err| Error::Failed(format!("bad search url: {err}")))?;
            u.query_pairs_mut()
                .append_pair("q", &a.query)
                .append_pair("format", "json");
            (
                http.get(u).header("accept", "application/json"),
                "/results",
                "content",
            )
        }
    };
    let res = req.send().await.map_err(net)?;
    if !res.status().is_success() {
        return Err(Error::Failed(format!(
            "{} returned {}",
            cfg.provider.name(),
            res.status()
        )));
    }
    let (bytes, _) = read(res, cap).await?;
    let v: Value = serde_json::from_slice(&bytes)
        .map_err(|err| Error::Failed(format!("bad {} reply: {err}", cfg.provider.name())))?;
    let text = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    Ok(Found::Hits(
        v.pointer(list)
            .and_then(Value::as_array)
            .map(|l| {
                l.iter()
                    .map(|r| Hit {
                        title: text(r, "title"),
                        url: text(r, "url"),
                        snippet: text(r, snip),
                    })
                    .filter(|h| !h.url.is_empty())
                    .collect()
            })
            .unwrap_or_default(),
    ))
}

async fn exa(
    http: &reqwest::Client,
    cfg: &Search,
    a: &SearchArgs,
    count: usize,
    cap: usize,
) -> Result<Found, Error> {
    let url = Url::parse(cfg.url.as_deref().unwrap_or(EXA_URL))
        .map_err(|err| Error::Failed(format!("bad search url: {err}")))?;
    let body = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": "web_search_exa",
            "arguments": { "query": a.query, "numResults": count, "objective": a.query },
        },
    });
    let mut req = http
        .post(url)
        .header("content-type", "application/json")
        .header("accept", "application/json, text/event-stream")
        .body(body.to_string());
    if let Some(k) = cfg.key.as_deref().filter(|k| !k.is_empty()) {
        req = req.header("x-api-key", k);
    }
    let res = req.send().await.map_err(|err| match net(err) {
        Error::Failed(m) => Error::Failed(format!(
            "the search service is unreachable ({m}); web_fetch still works"
        )),
        e => e,
    })?;
    let status = res.status();
    if matches!(status.as_u16(), 402 | 429) {
        return Err(Error::Failed(LIMITED.to_owned()));
    }
    if !status.is_success() {
        return Err(Error::Failed(format!("exa returned {status}")));
    }
    let (bytes, _) = read(res, cap).await?;
    let v = rpc(&String::from_utf8_lossy(&bytes))
        .ok_or_else(|| Error::Failed("bad exa reply".to_owned()))?;
    let failure = |m: &str| {
        Error::Failed(if limited(m) {
            LIMITED.to_owned()
        } else {
            format!("exa: {}", m.trim())
        })
    };
    if let Some(m) = v.pointer("/error/message").and_then(Value::as_str) {
        return Err(failure(m));
    }
    let text: String = v
        .pointer("/result/content")
        .and_then(Value::as_array)
        .map(|c| {
            c.iter()
                .filter_map(|p| p.get("text").and_then(Value::as_str))
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default();
    if v.pointer("/result/isError").and_then(Value::as_bool) == Some(true) {
        return Err(failure(&text));
    }
    let hits = blocks(&text);
    Ok(if hits.is_empty() && !text.trim().is_empty() {
        Found::Text(text)
    } else {
        Found::Hits(hits)
    })
}

fn limited(m: &str) -> bool {
    let m = m.to_ascii_lowercase();
    [
        "rate limit",
        "rate-limit",
        "too many requests",
        "payment",
        "free tier",
        "quota",
    ]
    .iter()
    .any(|k| m.contains(k))
}

fn rpc(body: &str) -> Option<Value> {
    let ok = |v: &Value| v.get("result").is_some() || v.get("error").is_some();
    let t = body.trim();
    if t.starts_with('{') {
        return serde_json::from_str(t).ok().filter(ok);
    }
    t.lines()
        .filter_map(|l| l.strip_prefix("data:"))
        .filter_map(|d| serde_json::from_str::<Value>(d.trim()).ok())
        .find(ok)
}

fn blocks(text: &str) -> Vec<Hit> {
    let mut parts = text.trim().split("\n\n---\n\nTitle: ");
    let Some(first) = parts.next().and_then(|f| f.strip_prefix("Title: ")) else {
        return Vec::new();
    };
    std::iter::once(first)
        .chain(parts)
        .filter_map(|b| {
            let (title, rest) = b.split_once('\n')?;
            let url = rest.lines().find_map(|l| l.strip_prefix("URL: "))?.trim();
            let snippet = rest.split_once("Highlights:").map_or("", |(_, s)| s);
            Some(Hit {
                title: title.to_owned(),
                url: url.to_owned(),
                snippet: snippet.replace("```", ""),
            })
        })
        .collect()
}
