use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::permission::check;
use crate::web::{NOTE, net, read, wrap};
use crate::{Ctx, Error, Output, ToolSpec};

const MAX_REPLY: usize = 2 * 1024 * 1024;
const SNIPPET: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Brave,
    Tavily,
    Searxng,
}

impl Provider {
    pub fn name(self) -> &'static str {
        match self {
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
        description: "Search the web: title, URL and snippet per result. Open pages with web_fetch.",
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

pub(crate) async fn run(args: SearchArgs, ctx: &Ctx) -> Result<Output, Error> {
    let Some(cfg) = ctx.web.search.clone() else {
        return Err(Error::Unknown("web_search".into()));
    };
    if args.query.trim().is_empty() {
        return Err(Error::Args("query is empty".into()));
    }
    check(ctx, "web_search", cfg.provider.name(), false).await?;
    let want = args.max_results.unwrap_or(5).clamp(1, 20);
    let filtered = !args.allowed_domains.is_empty() || !args.blocked_domains.is_empty();
    let ask = if filtered && cfg.provider != Provider::Tavily {
        20
    } else {
        want
    };
    let call = query(&cfg, &args, ask, ctx.web.max_body.min(MAX_REPLY));
    let hits = tokio::select! {
        r = tokio::time::timeout(ctx.web.timeout, call) => r.map_err(|_| {
            Error::Failed(format!("search timed out after {}ms", ctx.web.timeout.as_millis()))
        })??,
        () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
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

async fn query(cfg: &Search, a: &SearchArgs, count: usize, cap: usize) -> Result<Vec<Hit>, Error> {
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
    let req = match cfg.provider {
        Provider::Brave => {
            let mut u = base("https://api.search.brave.com/res/v1/web/search")?;
            u.query_pairs_mut()
                .append_pair("q", &a.query)
                .append_pair("count", &count.to_string());
            http.get(u)
                .header("x-subscription-token", key)
                .header("accept", "application/json")
        }
        Provider::Tavily => {
            let body = json!({
                "query": a.query,
                "max_results": count,
                "include_domains": a.allowed_domains,
                "exclude_domains": a.blocked_domains,
            });
            http.post(base("https://api.tavily.com/search")?)
                .header("authorization", format!("Bearer {key}"))
                .header("content-type", "application/json")
                .body(body.to_string())
        }
        Provider::Searxng => {
            let root = cfg.url.as_deref().unwrap_or_default().trim_end_matches('/');
            let mut u = Url::parse(&format!("{root}/search"))
                .map_err(|err| Error::Failed(format!("bad search url: {err}")))?;
            u.query_pairs_mut()
                .append_pair("q", &a.query)
                .append_pair("format", "json");
            http.get(u).header("accept", "application/json")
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
    let (list, snip) = match cfg.provider {
        Provider::Brave => (v.pointer("/web/results"), "description"),
        Provider::Tavily | Provider::Searxng => (v.get("results"), "content"),
    };
    let text = |r: &Value, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    Ok(list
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
        .unwrap_or_default())
}
