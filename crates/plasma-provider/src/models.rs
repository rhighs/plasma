//! Each provider's documented list-models API. Every listing keeps only
//! models that chat, and tool use where the provider says so.

use std::path::Path;
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use serde_json::{Value, json};

use crate::effort::{self, Levels};
use crate::error::Error;
use crate::provider::{Auth, Key, Provider, Wire};
use crate::stream::{AnthropicEndpoint, anthropic_headers, authorize};

/// Per-request deadline for model listing HTTP calls.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Upper bound on paginated `/models` requests so a misbehaving server cannot
/// loop forever.
const MAX_PAGES: usize = 50;
/// Maximum concurrent `/api/show` probes against a local Ollama server.
const OLLAMA_CONCURRENCY: usize = 8;

/// A model a provider lists, with the limits it reports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Listed {
    pub id: String,
    pub context: Option<u32>,
    pub output: Option<u32>,
    /// The reasoning levels the provider's own list reports for the model.
    pub levels: Option<Levels>,
}

/// `models`, and what its answers say about each model's reasoning levels, plus
/// a LiteLLM gateway's `/model/info`. The levels are kept for the life of the
/// process (`Provider::levels` reads them) and, with `dir`, on disk for a day.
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

/// Loads the levels saved under `dir`; false when they are missing or older
/// than a day, so the caller should discover again.
pub fn saved(dir: &Path, provider: &Provider) -> bool {
    effort::load(dir, provider)
}

/// Drops what is known about `provider`'s levels, in memory and under `dir`.
pub fn forget(dir: &Path, provider: &Provider) {
    effort::forget(provider);
    effort::drop_saved(dir, provider);
    provider.forget_responses();
}

/// Parses `base_url` with `url::Url` and returns its lowercase host, plus
/// `:port` when a non-default port is specified.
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

/// The provider's chat models, in the order it lists them.
pub async fn models(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
) -> Result<Vec<Listed>, Error> {
    let host = normalized_host(&provider.base_url);
    fetch(http, provider, key, &host).await
}

/// `host` picks the provider's API; tests point it at a local server.
async fn fetch(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    host: &str,
) -> Result<Vec<Listed>, Error> {
    let base = provider.base_url.trim_end_matches('/');
    let get = |url: String| async move {
        let rb = http.get(url).timeout(REQUEST_TIMEOUT);
        let rb = if provider.wire == Wire::Anthropic {
            authorize(
                anthropic_headers(rb, host, key, AnthropicEndpoint::Models),
                provider,
                key,
                provider.wire,
            )
        } else {
            authorize(rb, provider, key, provider.wire)
        };
        let res = rb.send().await?;
        if !res.status().is_success() {
            return Err(Error::Http {
                status: res.status().as_u16(),
                body: res
                    .text()
                    .await
                    .unwrap_or_default()
                    .chars()
                    .take(500)
                    .collect(),
                retry_after: None,
            });
        }
        Ok::<Value, Error>(res.json().await?)
    };
    let mut out = match host {
        _ if provider.auth == Auth::ChatGpt => {
            // codex-rs `codex-api/src/endpoint/models.rs`; the backend has no
            // public docs. The version only has to pass a minimum check.
            let v = get(format!("{base}/models?client_version=99.0.0")).await?;
            let mut all: Vec<&Value> = list(&v, "models")
                .filter(|m| m["visibility"].as_str().is_none_or(|s| s == "list"))
                .collect();
            all.sort_by_key(|m| m["priority"].as_i64().unwrap_or(i64::MAX));
            all.into_iter()
                .filter_map(|m| {
                    let mut l = listed(&m["slug"], &m["context_window"], &Value::Null)?;
                    l.levels = effort::codex(m);
                    Some(l)
                })
                .collect()
        }
        "openrouter.ai" => {
            let (mut out, mut offset) = (Vec::new(), 0usize);
            for _ in 0..MAX_PAGES {
                let v = get(format!("{base}/models?limit=1000&offset={offset}")).await?;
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
            // Together's `/v1/models` returns a top-level JSON array rather
            // than `{ "data": [...] }`.
            let v = get(format!("{base}/models")).await?;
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
        "api.fireworks.ai" => list(&get(format!("{base}/models")).await?, "data")
            .filter(|m| m["supports_tools"].as_bool() != Some(false) && chat_id(&m["id"]))
            .filter_map(|m| listed(&m["id"], &m["context_length"], &m["max_output_tokens"]))
            .collect(),
        "api.groq.com" => list(&get(format!("{base}/models")).await?, "data")
            .filter(|m| m["active"].as_bool() != Some(false) && chat_id(&m["id"]))
            .filter_map(|m| listed(&m["id"], &m["context_window"], &m["max_completion_tokens"]))
            .collect(),
        "api.deepseek.com" => {
            let root = base.trim_end_matches("/v1");
            list(&get(format!("{root}/models")).await?, "data")
                .filter(|m| {
                    m["output_modalities"].is_null() || has(&m["output_modalities"], "text")
                })
                .filter_map(|m| {
                    let mut l = listed(&m["id"], &m["context_window"], &m["max_output_tokens"])?;
                    l.levels = effort::deepseek(m);
                    Some(l)
                })
                .collect()
        }
        "api.mistral.ai" => list(&get(format!("{base}/models")).await?, "data")
            .filter(|m| {
                m["capabilities"]["completion_chat"].as_bool() == Some(true)
                    && m["capabilities"]["function_calling"].as_bool() == Some(true)
                    && m["archived"].as_bool() != Some(true)
            })
            .filter_map(|m| listed(&m["id"], &m["max_context_length"], &Value::Null))
            .collect(),
        "api.x.ai" => {
            // `/language-models` holds only chat models; `/models` adds the
            // context length.
            let all = get(format!("{base}/models")).await.unwrap_or(Value::Null);
            let v = get(format!("{base}/language-models")).await?;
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
        "opencode.ai" => {
            // Each model names the protocols it serves; an `openai-chat`
            // provider takes the chat-completions ones.
            let root = base.trim_end_matches("/v1").trim_end_matches("/openai");
            list(&get(format!("{root}/v1/models")).await?, "data")
                .filter(|m| {
                    m["type"].as_str().is_none_or(|t| t == "chat")
                        && m["capabilities"]["tools"]["supported"].as_bool() != Some(false)
                        && match provider.wire {
                            Wire::OpenaiChat => {
                                m["api"].is_null() || !m["api"]["chat-completions"].is_null()
                            }
                            Wire::OpenaiResponses => {
                                m["api"].is_null() || !m["api"]["responses"].is_null()
                            }
                            Wire::Anthropic => {
                                m["api"].is_null() || !m["api"]["messages"].is_null()
                            }
                        }
                })
                .filter_map(|m| listed(&m["id"], &m["limit"]["context"], &m["limit"]["output"]))
                .collect()
        }
        _ if host.ends_with(":11434") => {
            // `/api/show` is the only place Ollama names capabilities. Bound
            // concurrent probes so large local libraries do not open hundreds
            // of sockets at once.
            let root = base.trim_end_matches("/v1");
            let tags = get(format!("{root}/api/tags")).await?;
            let names: Vec<String> = list(&tags, "models")
                .filter_map(|m| m["name"].as_str().map(str::to_owned))
                .collect();
            let shown: Vec<(String, Option<Value>)> = stream::iter(names)
                .map(|name| async move {
                    let res = authorize(
                        http.post(format!("{root}/api/show"))
                            .timeout(REQUEST_TIMEOUT),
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
        _ if host.ends_with(":1234") => {
            let root = base.trim_end_matches("/v1");
            list(&get(format!("{root}/api/v1/models")).await?, "models")
                .filter(|m| m["type"].as_str() == Some("llm"))
                .filter_map(|m| {
                    let mut l = listed(&m["key"], &m["max_context_length"], &Value::Null)?;
                    l.levels = effort::lmstudio(m);
                    Some(l)
                })
                .collect()
        }
        _ if provider.wire == Wire::Anthropic => {
            let mut out = Vec::new();
            let mut after = String::new();
            let mut prev_last = String::new();
            for _ in 0..MAX_PAGES {
                let v = get(format!("{base}/models?limit=1000{after}")).await?;
                out.extend(list(&v, "data").filter_map(|m| {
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
                        let encoded = url::form_urlencoded::Serializer::new(String::new())
                            .append_pair("after_id", last)
                            .finish();
                        after = format!("&{encoded}");
                    }
                    _ => break,
                }
            }
            out
        }
        // OpenAI and every OpenAI-compatible server: `data[].id` and nothing
        // that tells a chat model from an embedding, audio or image one.
        // Gateways (LiteLLM, vLLM, OpenRouter clones) add a size under one of
        // several names.
        _ => list(&get(format!("{base}/models")).await?, "data")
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
    })
}

/// For a list without capability fields: drops the model families OpenAI
/// documents for embeddings, speech, transcription, images, video and
/// moderation, none of which take a chat request.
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
    use crate::provider::{Auth, Provider, Wire};

    /// Answers each request with the body of the first route whose prefix
    /// matches `METHOD path?query`.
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

        // Anthropic pagination stops cleanly if a server repeats `last_id`.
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
}
