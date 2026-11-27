//! Each provider's documented list-models API. Every listing keeps only
//! models that chat, and tool use where the provider says so.

use std::path::Path;

use serde_json::Value;

use crate::effort::{self, Levels};
use crate::error::Error;
use crate::provider::{Auth, Key, Provider};
use crate::stream::authorize;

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
}

/// The provider's chat models, in the order it lists them.
pub async fn models(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
) -> Result<Vec<Listed>, Error> {
    let host = provider
        .base_url
        .split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("");
    fetch(http, provider, key, host).await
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
        let rb = authorize(http.get(url), provider, key);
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
            let (mut out, mut offset) = (Vec::new(), 0);
            loop {
                let v = get(format!("{base}/models?limit=1000&offset={offset}")).await?;
                let n = list(&v, "data").count();
                offset += n;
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
                if n == 0 || offset as u64 >= v["total_count"].as_u64().unwrap_or(0) {
                    break out;
                }
            }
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
}
