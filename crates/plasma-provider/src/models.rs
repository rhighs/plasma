use std::path::Path;
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};

use crate::effort::{self, Levels};
use crate::error::Error;
use crate::provider::{Key, Price, Provider, Wire};
use crate::stream::{
    anthropic_headers, authorize, endpoint_url, endpoint_url_with_query, read_capped_text, root_url,
};

const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_PAGES: usize = 50;
const OLLAMA_CONCURRENCY: usize = 8;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Listed {
    pub id: String,
    pub context: Option<u32>,
    pub output: Option<u32>,
    pub levels: Option<Levels>,
    pub price: Option<Price>,
}

pub async fn discover(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    dir: Option<&Path>,
) -> Result<Vec<Listed>, Error> {
    let listed = models(http, provider, key).await?;
    effort::learn(http, provider, key, &listed).await;
    if let Some(dir) = dir {
        effort::save(dir, provider);
    }
    Ok(listed)
}

pub fn saved(dir: &Path, provider: &Provider) -> bool {
    effort::load(dir, provider)
}

pub fn forget(dir: &Path, provider: &Provider) {
    effort::forget(provider);
    effort::drop_saved(dir, provider);
    provider.forget_responses();
}

pub(crate) fn normalized_host(base_url: &str) -> String {
    let Ok(url) = url::Url::parse(base_url) else {
        return String::new();
    };
    let Some(host) = url.host_str() else {
        return String::new();
    };
    match url.port() {
        Some(port) => format!("{host}:{port}"),
        None => host.to_owned(),
    }
}

pub async fn models(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
) -> Result<Vec<Listed>, Error> {
    let host = normalized_host(&provider.base_url);
    fetch(http, provider, key, &host).await
}

async fn fetch(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    host: &str,
) -> Result<Vec<Listed>, Error> {
    let base = provider.base_url.as_str();
    let get = |url: String| async move {
        let rb = http.get(url).timeout(REQUEST_TIMEOUT);
        let rb = if provider.wire == Wire::Anthropic {
            authorize(anthropic_headers(rb, host), provider, key, provider.wire)
        } else {
            authorize(rb, provider, key, provider.wire)
        };
        let res = rb.send().await?;
        if !res.status().is_success() {
            let status = res.status().as_u16();
            return Err(Error::Http {
                status,
                body: read_capped_text(res, 4096, 500, REQUEST_TIMEOUT).await,
                retry_after: None,
            });
        }
        Ok::<Value, Error>(res.json().await?)
    };
    let mut out = match host {
        "openrouter.ai" => {
            let (mut out, mut offset) = (Vec::new(), 0usize);
            for _ in 0..MAX_PAGES {
                let offset_s = offset.to_string();
                let v = get(endpoint_url_with_query(
                    base,
                    "/models",
                    &[("limit", "1000"), ("offset", &offset_s)],
                ))
                .await?;
                let n = list(&v, "data").count();
                offset = offset.saturating_add(n);
                out.extend(
                    list(&v, "data")
                        .filter(|m| {
                            has(&m["supported_parameters"], "tools")
                                && (m["architecture"]["output_modalities"].is_null()
                                    || has(&m["architecture"]["output_modalities"], "text"))
                        })
                        .filter_map(|m| {
                            let mut l = listed(
                                &m["id"],
                                &m["context_length"],
                                &m["top_provider"]["max_completion_tokens"],
                            )?;
                            l.levels = effort::openrouter(m);
                            l.price = openrouter_price(&m["pricing"]);
                            Some(l)
                        }),
                );
                let total = v["total_count"].as_u64().unwrap_or(0);
                if n == 0 || u64::try_from(offset).unwrap_or(u64::MAX) >= total {
                    break;
                }
            }
            out
        }
        "api.together.xyz" => {
            let v = get(endpoint_url(base, "/models")).await?;
            let items = v
                .as_array()
                .or_else(|| v["data"].as_array())
                .into_iter()
                .flatten();
            items
                .filter(|m| m["type"].as_str().is_none_or(|t| t == "chat") && chat_id(&m["id"]))
                .filter_map(|m| listed(&m["id"], &m["context_length"], &Value::Null))
                .collect()
        }
        "api.fireworks.ai" => list(&get(endpoint_url(base, "/models")).await?, "data")
            .filter(|m| m["supports_tools"].as_bool() != Some(false) && chat_id(&m["id"]))
            .filter_map(|m| listed(&m["id"], &m["context_length"], &m["max_output_tokens"]))
            .collect(),
        "api.groq.com" => list(&get(endpoint_url(base, "/models")).await?, "data")
            .filter(|m| m["active"].as_bool() != Some(false) && chat_id(&m["id"]))
            .filter_map(|m| listed(&m["id"], &m["context_window"], &m["max_completion_tokens"]))
            .collect(),
        "api.deepseek.com" => list(&get(root_url(base, &["/v1"], "/models")).await?, "data")
            .filter(|m| m["output_modalities"].is_null() || has(&m["output_modalities"], "text"))
            .filter_map(|m| {
                let mut l = listed(&m["id"], &m["context_window"], &m["max_output_tokens"])?;
                l.levels = effort::deepseek(m);
                Some(l)
            })
            .collect(),
        "api.mistral.ai" => list(&get(endpoint_url(base, "/models")).await?, "data")
            .filter(|m| {
                m["capabilities"]["completion_chat"].as_bool() == Some(true)
                    && m["capabilities"]["function_calling"].as_bool() == Some(true)
                    && m["archived"].as_bool() != Some(true)
            })
            .filter_map(|m| listed(&m["id"], &m["max_context_length"], &Value::Null))
            .collect(),
        "api.x.ai" => {
            let all = get(endpoint_url(base, "/models"))
                .await
                .unwrap_or(Value::Null);
            let v = get(endpoint_url(base, "/language-models")).await?;
            list(&v, "models")
                .filter(|m| {
                    m["output_modalities"].is_null() || has(&m["output_modalities"], "text")
                })
                .filter_map(|m| {
                    let ctx = list(&all, "data")
                        .find(|a| a["id"] == m["id"])
                        .map_or(Value::Null, |a| a["context_length"].clone());
                    let mut l = listed(&m["id"], &ctx, &Value::Null)?;
                    l.levels = effort::xai(m);
                    Some(l)
                })
                .collect()
        }
        "opencode.ai" => list(
            &get(root_url(base, &["/v1", "/openai"], "/v1/models")).await?,
            "data",
        )
        .filter(|m| {
            m["type"].as_str().is_none_or(|t| t == "chat")
                && m["capabilities"]["tools"]["supported"].as_bool() != Some(false)
        })
        .filter_map(|m| {
            let limit = &m["limit"];
            let ctx = if limit["input"].is_u64() {
                &limit["input"]
            } else {
                &limit["context"]
            };
            let mut l = listed(&m["id"], ctx, &limit["output"])?;
            l.levels = effort::opencode(m);
            l.price = opencode_price(&m["cost"]["text"]);
            Some(l)
        })
        .collect(),
        _ if host.ends_with(":11434") => {
            let tags = get(root_url(base, &["/v1"], "/api/tags")).await?;
            let show_url = root_url(base, &["/v1"], "/api/show");
            let names: Vec<String> = list(&tags, "models")
                .filter_map(|m| m["name"].as_str().map(str::to_owned))
                .collect();
            let shown: Vec<(String, Option<Value>)> = stream::iter(names)
                .map(|name| {
                    let show_url = show_url.clone();
                    async move {
                        let res = authorize(
                            http.post(&show_url).timeout(REQUEST_TIMEOUT),
                            provider,
                            key,
                            provider.wire,
                        )
                        .json(&json!({ "model": name }))
                        .send()
                        .await
                        .ok();
                        let body = match res {
                            Some(r) => r.json::<Value>().await.ok(),
                            None => None,
                        };
                        (name, body)
                    }
                })
                .buffered(OLLAMA_CONCURRENCY)
                .collect()
                .await;
            shown
                .into_iter()
                .filter_map(|(name, show)| {
                    let show = show?;
                    if !has(&show["capabilities"], "completion")
                        || !has(&show["capabilities"], "tools")
                    {
                        return None;
                    }
                    let ctx = show["model_info"]
                        .as_object()
                        .and_then(|info| {
                            info.iter()
                                .find(|(k, _)| k.ends_with(".context_length"))
                                .map(|(_, v)| v.clone())
                        })
                        .unwrap_or(Value::Null);
                    let mut l = listed(&json!(name), &ctx, &Value::Null)?;
                    l.levels = effort::ollama(&show);
                    Some(l)
                })
                .collect()
        }
        _ if host.ends_with(":1234") => list(
            &get(root_url(base, &["/v1"], "/api/v1/models")).await?,
            "models",
        )
        .filter(|m| m["type"].as_str() == Some("llm"))
        .filter_map(|m| {
            let mut l = listed(&m["key"], &m["max_context_length"], &Value::Null)?;
            l.levels = effort::lmstudio(m);
            Some(l)
        })
        .collect(),
        _ if provider.wire == Wire::Gemini => {
            let mut out = Vec::new();
            let mut page_token: Option<String> = None;
            let mut prev_token = String::new();
            for _ in 0..MAX_PAGES {
                let mut query = vec![("pageSize", "1000")];
                if let Some(t) = page_token.as_deref() {
                    query.push(("pageToken", t));
                }
                let v = get(endpoint_url_with_query(base, "/models", &query)).await?;
                out.extend(
                    list(&v, "models")
                        .filter(|m| {
                            m["supportedGenerationMethods"].is_null()
                                || has(&m["supportedGenerationMethods"], "generateContent")
                        })
                        .filter_map(|m| {
                            let raw = m["name"]
                                .as_str()
                                .or_else(|| m["baseModelId"].as_str())
                                .or_else(|| m["id"].as_str())?;
                            let id = raw.strip_prefix("models/").unwrap_or(raw);
                            if id.is_empty() || !gemini_chat_id(id) {
                                return None;
                            }
                            let mut l =
                                listed(&json!(id), &m["inputTokenLimit"], &m["outputTokenLimit"])?;
                            l.levels = effort::gemini(m);
                            Some(l)
                        }),
                );
                match v["nextPageToken"].as_str() {
                    Some(tok) if !tok.is_empty() && tok != prev_token => {
                        prev_token = tok.to_owned();
                        page_token = Some(tok.to_owned());
                    }
                    _ => break,
                }
            }
            out
        }
        _ if provider.wire == Wire::Anthropic => {
            let mut out = Vec::new();
            let mut after: Option<String> = None;
            let mut prev_last = String::new();
            for _ in 0..MAX_PAGES {
                let mut query = vec![("limit", "1000")];
                if let Some(a) = after.as_deref() {
                    query.push(("after_id", a));
                }
                let v = get(endpoint_url_with_query(base, "/models", &query)).await?;
                out.extend(list(&v, "data").filter_map(|m| {
                    if m["lifecycle"].as_str() == Some("retired") {
                        return None;
                    }
                    let mut l = listed(&m["id"], &m["max_input_tokens"], &m["max_tokens"])?;
                    l.levels = effort::anthropic(m);
                    Some(l)
                }));
                match v["last_id"].as_str() {
                    Some(last)
                        if v["has_more"].as_bool() == Some(true)
                            && !last.is_empty()
                            && last != prev_last =>
                    {
                        prev_last = last.to_owned();
                        after = Some(last.to_owned());
                    }
                    _ => break,
                }
            }
            out
        }
        _ => list(&get(endpoint_url(base, "/models")).await?, "data")
            .filter(|m| chat_id(&m["id"]))
            .filter_map(|m| {
                let first = |keys: &[&str]| {
                    keys.iter()
                        .map(|k| &m[*k])
                        .find(|v| v.as_u64().is_some_and(|n| n > 0))
                        .unwrap_or(&Value::Null)
                };
                listed(
                    &m["id"],
                    first(&[
                        "context_length",
                        "context_window",
                        "max_input_tokens",
                        "max_model_len",
                    ]),
                    first(&["max_output_tokens", "max_completion_tokens"]),
                )
            })
            .collect(),
    };
    let mut seen = std::collections::HashSet::new();
    out.retain(|m: &Listed| seen.insert(m.id.clone()));
    Ok(out)
}

fn list<'a>(v: &'a Value, field: &str) -> impl Iterator<Item = &'a Value> {
    v[field].as_array().into_iter().flatten()
}

fn has(v: &Value, want: &str) -> bool {
    v.as_array()
        .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(want)))
}

fn listed(id: &Value, context: &Value, output: &Value) -> Option<Listed> {
    let n = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
    Some(Listed {
        id: id.as_str().filter(|s| !s.is_empty())?.to_owned(),
        context: n(context),
        output: n(output),
        levels: None,
        price: None,
    })
}

fn openrouter_price(v: &Value) -> Option<Price> {
    let per_million = |k: &str| {
        v[k].as_str()
            .and_then(|s| s.trim().parse::<f64>().ok())
            .or_else(|| v[k].as_f64())
            .filter(|n| n.is_finite() && *n >= 0.0)
            .map(|n| n * 1e6)
    };
    Some(Price {
        input: per_million("prompt")?,
        output: per_million("completion")?,
        cache_read: per_million("input_cache_read").unwrap_or_default(),
        cache_write: per_million("input_cache_write").unwrap_or_default(),
        ..Price::default()
    })
}

fn opencode_price(v: &Value) -> Option<Price> {
    let cache = &v["input"]["cache"];
    let write = &cache["write"];
    Some(Price {
        input: v["input"]["price"].as_f64()?,
        output: v["output"]["price"].as_f64()?,
        cache_read: cache["read"].as_f64().unwrap_or_default(),
        cache_write: [write, &write["30m"], &write["5m"]]
            .into_iter()
            .find_map(Value::as_f64)
            .unwrap_or_default(),
        ..Price::default()
    })
}

fn gemini_chat_id(id: &str) -> bool {
    let lower = id.to_ascii_lowercase();
    if !chat_id(&json!(lower)) {
        return false;
    }
    const EXCLUDE: &[&str] = &[
        "imagen",
        "veo",
        "lyria",
        "native-audio",
        "robotics",
        "computer-use",
    ];
    if lower == "aqa" || EXCLUDE.iter().any(|x| lower.contains(x)) {
        return false;
    }
    !lower.split('-').any(|seg| matches!(seg, "image" | "live"))
}

fn chat_id(id: &Value) -> bool {
    const NOT_CHAT: &[&str] = &[
        "embed",
        "whisper",
        "tts",
        "transcribe",
        "dall-e",
        "gpt-image",
        "sora",
        "moderation",
        "realtime",
        "davinci",
        "babbage",
    ];
    id.as_str()
        .is_some_and(|id| !NOT_CHAT.iter().any(|x| id.contains(x)))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::fetch;
    use crate::effort::{self, Think};
    use crate::provider::{Auth, Discovery, Model, Price, Provider, Wire};
    use crate::types::Usage;

    async fn serve(routes: Vec<(&'static str, Value)>) -> std::io::Result<String> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let line = head.lines().next().unwrap_or("");
                let target = line.rsplit_once(' ').map_or("", |(t, _)| t);
                let body = routes
                    .iter()
                    .find(|(p, _)| target.starts_with(p))
                    .map_or_else(|| "{}".to_owned(), |(_, b)| b.to_string());
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(res.as_bytes()).await;
            }
        });
        Ok(url)
    }

    #[tokio::test]
    async fn a_gateway_reports_its_context_under_any_common_name()
    -> Result<(), Box<dyn std::error::Error>> {
        let url = serve(vec![(
            "GET /v1/models",
            json!({ "data": [
                { "id": "a", "max_input_tokens": 200000, "max_output_tokens": 64000 },
                { "id": "b", "context_length": 128000 },
                { "id": "c" },
            ] }),
        )])
        .await?;
        let c = Provider {
            name: "g".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("{url}/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let http = crate::http_client()?;
        let got = fetch(&http, &c, None, "gateway.test").await?;
        let sizes: Vec<_> = got
            .iter()
            .map(|m| (m.id.as_str(), m.context, m.output))
            .collect();
        assert_eq!(
            sizes,
            [
                ("a", Some(200_000), Some(64_000)),
                ("b", Some(128_000), None),
                ("c", None, None)
            ]
        );
        Ok(())
    }

    #[tokio::test]
    async fn together_top_level_array_and_anthropic_bounded_pagination_work()
    -> Result<(), Box<dyn std::error::Error>> {
        let together_url = serve(vec![(
            "GET /v1/models",
            json!([
                { "id": "meta-llama/Llama-3.3-70B", "type": "chat", "context_length": 131072 },
                { "id": "together/embed-v1", "type": "embedding", "context_length": 8192 },
            ]),
        )])
        .await?;
        let together = Provider {
            name: "together".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("{together_url}/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let http = crate::http_client()?;
        let got = fetch(&http, &together, None, "api.together.xyz").await?;
        let ids: Vec<(&str, Option<u32>)> =
            got.iter().map(|m| (m.id.as_str(), m.context)).collect();
        assert_eq!(ids, [("meta-llama/Llama-3.3-70B", Some(131_072))]);

        let ant_url = serve(vec![(
            "GET /v1/models",
            json!({
                "data": [{ "id": "claude-sonnet-4-6", "max_input_tokens": 200000, "max_tokens": 64000 }],
                "has_more": true,
                "last_id": "claude-sonnet-4-6"
            }),
        )])
        .await?;
        let ant = Provider {
            name: "anthropic".into(),
            wire: Wire::Anthropic,
            base_url: format!("{ant_url}/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let got = fetch(&http, &ant, None, "api.anthropic.com").await?;
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].id, "claude-sonnet-4-6");
        Ok(())
    }

    #[tokio::test]
    async fn openrouter_pricing_fills_in_cost_unless_configured_and_survives_a_restart()
    -> Result<(), Box<dyn std::error::Error>> {
        let tools = json!(["tools"]);
        let url = serve(vec![(
            "GET /api/v1/models",
            json!({ "total_count": 4, "data": [
                { "id": "a/cached", "supported_parameters": tools, "pricing": {
                    "prompt": "0.000003", "completion": "0.000015",
                    "input_cache_read": "0.0000003", "input_cache_write": "0.00000375" } },
                { "id": "b/plain", "supported_parameters": tools, "pricing": {
                    "prompt": "0.0000005", "completion": "0.0000015" } },
                { "id": "openrouter/auto", "supported_parameters": tools, "pricing": {
                    "prompt": "-1", "completion": "-1" } },
                { "id": "c/unpriced", "supported_parameters": tools },
            ] }),
        )])
        .await?;
        let mut c = Provider {
            name: "or-price".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("{url}/api/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning {
                discovery: Discovery::None,
                ..crate::Reasoning::default()
            },
        };
        let http = crate::http_client()?;
        let got = fetch(&http, &c, None, "openrouter.ai").await?;
        let close = |p: Option<Price>, want: [f64; 4]| {
            p.is_some_and(|p| {
                [p.input, p.output, p.cache_read, p.cache_write]
                    .iter()
                    .zip(want)
                    .all(|(x, y)| (x - y).abs() < 1e-9)
            })
        };
        let by_id = |id: &str| got.iter().find(|m| m.id == id).and_then(|m| m.price);
        assert!(close(by_id("a/cached"), [3.0, 15.0, 0.3, 3.75]));
        assert!(close(by_id("b/plain"), [0.5, 1.5, 0.0, 0.0]));
        assert_eq!(by_id("openrouter/auto"), None);
        assert_eq!(by_id("c/unpriced"), None);

        effort::learn(&http, &c, None, &got).await;
        assert!(close(c.price("a/cached"), [3.0, 15.0, 0.3, 3.75]));
        assert_eq!(c.price("openrouter/auto"), None);
        let cost = |c: &Provider, charge: Option<f64>| {
            let usage = Usage {
                input: 1_000_000,
                charge,
                ..Usage::default()
            };
            c.cost("a/cached", &usage)
        };
        assert!(cost(&c, None).is_some_and(|n| (n - 3.0).abs() < 1e-9));
        assert_eq!(cost(&c, Some(0.7)), Some(0.7));
        let declared = Price {
            input: 1.0,
            output: 2.0,
            ..Price::default()
        };
        c.models.push(Model {
            id: "a/cached".into(),
            price: Some(declared),
            ..Model::default()
        });
        assert_eq!(c.price("a/cached"), Some(declared));
        assert_eq!(cost(&c, Some(0.7)), Some(1.0));
        c.models.clear();

        let dir = std::env::temp_dir().join(format!("plasma-or-price-{}", std::process::id()));
        effort::save(&dir, &c);
        effort::forget(&c);
        assert_eq!(c.price("b/plain"), None);
        assert!(effort::load(&dir, &c));
        assert!(close(c.price("b/plain"), [0.5, 1.5, 0.0, 0.0]));

        let file = dir.join("or-price.json");
        let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file)?)?;
        saved
            .as_object_mut()
            .ok_or("invalid cache")?
            .remove("prices");
        std::fs::write(&file, saved.to_string())?;
        effort::forget(&c);
        assert!(
            effort::load(&dir, &c),
            "old caches without prices still load"
        );
        assert_eq!(c.price("b/plain"), None);
        effort::drop_saved(&dir, &c);
        let _ = std::fs::remove_dir_all(&dir);
        Ok(())
    }

    #[tokio::test]
    async fn opencode_lists_every_chat_model_with_tools_whatever_its_native_api()
    -> Result<(), Box<dyn std::error::Error>> {
        let tools = json!({ "supported": true });
        let url = serve(vec![(
            "GET /inference/v1/models",
            json!({ "object": "list", "data": [
                { "id": "claude-opus-4-5", "type": "chat",
                    "limit": { "context": 200000, "output": 64000 },
                    "cost": { "text": {
                        "input": { "price": 5, "cache": { "read": 0.5, "write": 6.25 } },
                        "output": { "price": 25 } } },
                    "capabilities": { "tools": tools, "reasoning": { "supported": true,
                        "effort": ["low", "medium", "high"], "budget": { "min": 1024 } } },
                    "api": { "messages": {} } },
                { "id": "gpt-6.2-sol", "type": "chat",
                    "limit": { "context": 1050000, "input": 922000, "output": 128000 },
                    "cost": { "text": {
                        "input": { "price": 2, "cache": { "read": 0.1,
                            "write": { "12h": 5, "30m": 2.5 } } },
                        "output": { "price": 10 } } },
                    "capabilities": { "tools": tools, "reasoning": { "supported": true,
                        "effort": ["low", "medium", "high", "xhigh", "max"] } },
                    "api": { "responses": {} } },
                { "id": "gemini-helium", "type": "chat",
                    "limit": { "context": 1048576, "output": 65536 },
                    "cost": { "text": {
                        "input": { "price": 1.5, "cache": { "read": 0.075 } },
                        "output": { "price": 7.5 } } },
                    "capabilities": { "tools": tools, "reasoning": { "supported": true,
                        "default": { "type": "effort", "value": "high" },
                        "effort": ["minimal", "low", "medium", "high", "xhigh"] } },
                    "api": { "generate-content": {}, "interactions": {} } },
                { "id": "big-pickle", "type": "chat",
                    "limit": { "context": 200000, "input": 160000, "output": 32000 },
                    "cost": { "text": {
                        "input": { "price": 0, "cache": { "read": 0, "write": 0 } },
                        "output": { "price": 0 } } },
                    "capabilities": { "tools": tools, "reasoning": { "supported": true } },
                    "api": { "chat-completions": {} } },
                { "id": "ttl-by-minutes", "type": "chat",
                    "cost": { "text": {
                        "input": { "price": 1, "cache": { "write": { "1h": 2, "5m": 1.25 } } },
                        "output": { "price": 5 } } },
                    "capabilities": { "tools": tools, "reasoning": { "supported": false } },
                    "api": { "messages": {} } },
                { "id": "no-tools", "type": "chat",
                    "capabilities": { "tools": { "supported": false } },
                    "api": { "chat-completions": {} } },
                { "id": "bge-m3", "type": "embedding", "api": { "embeddings": {} } },
                { "id": "bare", "object": "model", "created": 1, "owned_by": "opencode" },
            ] }),
        )])
        .await?;
        let c = Provider {
            name: "opencode".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("{url}/inference/openai/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let got = fetch(&crate::http_client()?, &c, None, "opencode.ai").await?;
        let sizes: Vec<_> = got
            .iter()
            .map(|m| (m.id.as_str(), m.context, m.output))
            .collect();
        assert_eq!(
            sizes,
            [
                ("claude-opus-4-5", Some(200_000), Some(64_000)),
                ("gpt-6.2-sol", Some(922_000), Some(128_000)),
                ("gemini-helium", Some(1_048_576), Some(65_536)),
                ("big-pickle", Some(160_000), Some(32_000)),
                ("ttl-by-minutes", None, None),
                ("bare", None, None),
            ]
        );
        let price = |input, output, cache_read, cache_write| {
            Some(Price {
                input,
                output,
                cache_read,
                cache_write,
                ..Price::default()
            })
        };
        let prices: Vec<_> = got.iter().map(|m| m.price).collect();
        assert_eq!(
            prices,
            [
                price(5.0, 25.0, 0.5, 6.25),
                price(2.0, 10.0, 0.1, 2.5),
                price(1.5, 7.5, 0.075, 0.0),
                price(0.0, 0.0, 0.0, 0.0),
                price(1.0, 5.0, 0.0, 1.25),
                None,
            ]
        );
        let levels: Vec<_> = got
            .iter()
            .map(|m| {
                let l = m.levels.as_ref()?;
                let efforts: Vec<_> = l.efforts.iter().map(|e| e.as_str()).collect();
                Some((
                    efforts.join(" "),
                    l.default.as_ref().map(|e| e.as_str()),
                    l.think,
                ))
            })
            .collect();
        let has = |efforts: &str, default, think| Some((efforts.to_owned(), default, think));
        assert_eq!(
            levels,
            [
                has("low medium high", None, Some(Think::Both)),
                has("low medium high xhigh max", None, Some(Think::Adaptive)),
                has(
                    "minimal low medium high xhigh",
                    Some("high"),
                    Some(Think::Adaptive)
                ),
                None,
                has("", None, None),
                None,
            ]
        );
        Ok(())
    }

    #[test]
    fn normalized_host_lowercases_and_omits_default_ports() {
        assert_eq!(
            super::normalized_host("https://OpenRouter.AI:443/api/v1"),
            "openrouter.ai"
        );
        assert_eq!(
            super::normalized_host("https://user:pass@API.DEEPSEEK.COM/v1?x=1"),
            "api.deepseek.com"
        );
        assert_eq!(
            super::normalized_host("http://localhost:11434/v1"),
            "localhost:11434"
        );
        assert_eq!(
            super::normalized_host("http://[::1]:11434/v1"),
            "[::1]:11434"
        );
        assert_eq!(
            super::normalized_host("https://openrouter.ai:8443/api/v1"),
            "openrouter.ai:8443"
        );
    }

    #[tokio::test]
    async fn anthropic_pagination_percent_encodes_after_id()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_srv = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            for page in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let line = head.lines().next().unwrap_or("").to_owned();
                if let Ok(mut guard) = seen_srv.lock() {
                    guard.push(line);
                }
                let body = if page == 0 {
                    json!({
                        "data": [{ "id": "m/1&x=2+3" }],
                        "has_more": true,
                        "last_id": "m/1&x=2+3"
                    })
                } else {
                    json!({
                        "data": [{ "id": "m2" }],
                        "has_more": false,
                        "last_id": "m2"
                    })
                }
                .to_string();
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(res.as_bytes()).await;
            }
        });
        let ant = Provider {
            name: "anthropic".into(),
            wire: Wire::Anthropic,
            base_url: format!("{url}/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let got = fetch(&crate::http_client()?, &ant, None, "api.anthropic.com").await?;
        let ids: Vec<&str> = got.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["m/1&x=2+3", "m2"]);
        let requests = seen.lock().map_err(|e| e.to_string())?.clone();
        assert_eq!(requests.len(), 2);
        assert!(
            requests[1].contains("after_id=m%2F1%26x%3D2%2B3"),
            "{requests:?}"
        );
        Ok(())
    }

    #[tokio::test]
    async fn invalid_json_response_maps_to_non_retryable_decode_error()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        tokio::spawn(async move {
            if let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let body = "<html>not json</html>";
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(res.as_bytes()).await;
            }
        });
        let p = Provider {
            name: "badjson".into(),
            wire: Wire::OpenaiChat,
            base_url: format!("{url}/v1"),
            auth: Auth::None,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let err = crate::models(&crate::http_client()?, &p, None)
            .await
            .err()
            .ok_or("expected decode error")?;
        assert!(matches!(err, crate::Error::Decode(_)), "{err:?}");
        assert!(!err.retryable(), "{err:?}");
        Ok(())
    }

    #[tokio::test]
    async fn gemini_models_list_paginates_filters_and_reads_limits_and_thinking()
    -> Result<(), Box<dyn std::error::Error>> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen_srv = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            for page in 0..2 {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                if let Ok(mut guard) = seen_srv.lock() {
                    guard.push(head);
                }
                let body = if page == 0 {
                    json!({
                        "models": [
                            {
                                "name": "models/gemini-4-neon",
                                "inputTokenLimit": 1048576,
                                "outputTokenLimit": 65536,
                                "supportedGenerationMethods": ["generateContent", "countTokens"],
                                "thinking": true
                            },
                            {
                                "name": "models/gemini-embedding-2",
                                "inputTokenLimit": 8192,
                                "outputTokenLimit": 1,
                                "supportedGenerationMethods": ["embedContent"]
                            },
                            {
                                "name": "models/gemini-3.1-flash-image",
                                "inputTokenLimit": 65536,
                                "outputTokenLimit": 32768,
                                "supportedGenerationMethods": ["generateContent"]
                            },
                            {
                                "name": "models/gemini-2.5-flash-preview-tts",
                                "inputTokenLimit": 8192,
                                "outputTokenLimit": 16384,
                                "supportedGenerationMethods": ["generateContent"]
                            }
                        ],
                        "nextPageToken": "tok/2"
                    })
                } else {
                    json!({
                        "models": [
                            {
                                "name": "models/gemini-2.0-flash",
                                "inputTokenLimit": 1048576,
                                "outputTokenLimit": 8192,
                                "supportedGenerationMethods": ["generateContent"],
                                "thinking": false
                            }
                        ]
                    })
                }
                .to_string();
                let res = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = sock.write_all(res.as_bytes()).await;
            }
        });
        let p = Provider {
            name: "google".into(),
            wire: Wire::Gemini,
            base_url: format!("{url}/v1beta"),
            auth: Auth::Key {
                env: "GEMINI_API_KEY".into(),
                header: None,
            },
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        };
        let key = crate::Key::new("g-list-key");
        let got = fetch(
            &crate::http_client()?,
            &p,
            Some(&key),
            "generativelanguage.googleapis.com",
        )
        .await?;
        let summary: Vec<_> = got
            .iter()
            .map(|m| (m.id.as_str(), m.context, m.output, m.levels.is_some()))
            .collect();
        assert_eq!(
            summary,
            [
                ("gemini-4-neon", Some(1_048_576), Some(65_536), false),
                ("gemini-2.0-flash", Some(1_048_576), Some(8_192), true),
            ]
        );
        let requests = seen.lock().map_err(|e| e.to_string())?.clone();
        assert_eq!(requests.len(), 2);
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("x-goog-api-key: g-list-key")
        );
        assert!(requests[1].contains("pageToken=tok%2F2"), "{requests:?}");
        Ok(())
    }
}
