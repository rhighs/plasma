//! Each provider's documented list-models API. Every listing keeps only
//! models that chat, and tool use where the provider says so.

use std::path::Path;

use futures_util::future::join_all;
use serde_json::{Value, json};

use crate::cell::{Auth, Cell, Key, Wire};
use crate::effort::{self, Levels};
use crate::error::Error;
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
/// process (`Cell::levels` reads them) and, with `dir`, on disk for a day.
pub async fn discover(
    http: &reqwest::Client,
    cell: &Cell,
    key: Option<&Key>,
    dir: Option<&Path>,
) -> Result<Vec<Listed>, Error> {
    let listed = models(http, cell, key).await?;
    effort::learn(http, cell, key, &listed).await;
    if let Some(dir) = dir {
        effort::save(dir, cell);
    }
    Ok(listed)
}

/// Loads the levels saved under `dir`; false when they are missing or older
/// than a day, so the caller should discover again.
pub fn saved(dir: &Path, cell: &Cell) -> bool {
    effort::load(dir, cell)
}

/// Drops what is known about `cell`'s levels, in memory and under `dir`.
pub fn forget(dir: &Path, cell: &Cell) {
    effort::forget(cell);
    effort::drop_saved(dir, cell);
}

/// The provider's chat models, in the order it lists them.
pub async fn models(
    http: &reqwest::Client,
    cell: &Cell,
    key: Option<&Key>,
) -> Result<Vec<Listed>, Error> {
    let host = cell
        .base_url
        .split("://")
        .nth(1)
        .and_then(|rest| rest.split('/').next())
        .unwrap_or("");
    fetch(http, cell, key, host).await
}

/// `host` picks the provider's API; tests point it at a local server.
async fn fetch(
    http: &reqwest::Client,
    cell: &Cell,
    key: Option<&Key>,
    host: &str,
) -> Result<Vec<Listed>, Error> {
    let base = cell.base_url.trim_end_matches('/');
    let get = |url: String| async move {
        let rb = http.get(url);
        let rb = match (host, key) {
            ("generativelanguage.googleapis.com", Some(k)) => {
                rb.header("x-goog-api-key", k.secret.as_str())
            }
            _ if cell.wire == Wire::Anthropic => {
                authorize(rb.header("anthropic-version", "2023-06-01"), cell, key)
            }
            _ => authorize(rb, cell, key),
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
        _ if cell.auth == Auth::ChatGpt => {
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
        "generativelanguage.googleapis.com" => {
            // The OpenAI-compatible list documents no fields; the native one
            // names generation methods and token limits.
            let root = base.trim_end_matches("/openai");
            let mut out = Vec::new();
            let mut token = String::new();
            loop {
                let v = get(format!("{root}/models?pageSize=1000&pageToken={token}")).await?;
                out.extend(
                    list(&v, "models")
                        .filter(|m| has(&m["supportedGenerationMethods"], "generateContent"))
                        .filter_map(|m| {
                            let id = m["name"].as_str()?.trim_start_matches("models/");
                            listed(&json!(id), &m["inputTokenLimit"], &m["outputTokenLimit"])
                        }),
                );
                match v["nextPageToken"].as_str().filter(|t| !t.is_empty()) {
                    Some(t) => token = t.to_owned(),
                    None => break out,
                }
            }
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
                .filter_map(|m| listed(&m["id"], &m["context_window"], &m["max_output_tokens"]))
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
                    listed(&m["id"], &ctx, &Value::Null)
                })
                .collect()
        }
        "opencode.ai" => {
            // Each model names the protocols it serves; an `openai-chat`
            // cell takes the chat-completions ones.
            let root = base.trim_end_matches("/v1").trim_end_matches("/openai");
            list(&get(format!("{root}/v1/models")).await?, "data")
                .filter(|m| {
                    m["type"].as_str().is_none_or(|t| t == "chat")
                        && m["capabilities"]["tools"]["supported"].as_bool() != Some(false)
                        && match cell.wire {
                            Wire::OpenaiChat => !m["api"]["chat-completions"].is_null(),
                            Wire::OpenaiResponses => !m["api"]["responses"].is_null(),
                            Wire::Anthropic => !m["api"]["messages"].is_null(),
                        }
                })
                .filter_map(|m| listed(&m["id"], &m["limit"]["context"], &m["limit"]["output"]))
                .collect()
        }
        _ if host.ends_with(":11434") => {
            // `/api/show` is the only place Ollama names capabilities.
            let root = base.trim_end_matches("/v1");
            let tags = get(format!("{root}/api/tags")).await?;
            let names: Vec<String> = list(&tags, "models")
                .filter_map(|m| m["name"].as_str().map(str::to_owned))
                .collect();
            let shown = join_all(names.iter().map(|name| async move {
                let res = authorize(http.post(format!("{root}/api/show")), cell, key)
                    .json(&json!({ "model": name }))
                    .send()
                    .await
                    .ok()?;
                res.json::<Value>().await.ok()
            }))
            .await;
            names
                .iter()
                .zip(shown)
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
        _ if cell.wire == Wire::Anthropic => {
            let mut out = Vec::new();
            let mut after = String::new();
            loop {
                let v = get(format!("{base}/models?limit=1000{after}")).await?;
                out.extend(list(&v, "data").filter_map(|m| {
                    let mut l = listed(&m["id"], &m["max_input_tokens"], &m["max_tokens"])?;
                    l.levels = effort::anthropic(m);
                    Some(l)
                }));
                match v["last_id"].as_str() {
                    Some(last) if v["has_more"].as_bool() == Some(true) => {
                        after = format!("&after_id={last}");
                    }
                    _ => break out,
                }
            }
        }
        // OpenAI and every OpenAI-compatible server: `data[].id` and nothing
        // that tells a chat model from an embedding, audio or image one.
        _ => list(&get(format!("{base}/models")).await?, "data")
            .filter(|m| chat_id(&m["id"]))
            .filter_map(|m| listed(&m["id"], &Value::Null, &Value::Null))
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
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::{Listed, fetch};
    use crate::cell::{Auth, Cell, Key, Wire};

    type Test = Result<(), Box<dyn std::error::Error>>;
    type Seen = Arc<Mutex<Vec<String>>>;

    /// Answers each request with the body of the first route whose prefix
    /// matches `METHOD path?query`, and records every request head.
    async fn serve(routes: Vec<(&'static str, Value)>) -> std::io::Result<(String, Seen)> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let seen = Seen::default();
        let log = Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = vec![0u8; 16384];
                let n = sock.read(&mut buf).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let line = head.lines().next().unwrap_or("").to_owned();
                let target = line.rsplit_once(' ').map_or("", |(t, _)| t).to_owned();
                if let Ok(mut l) = log.lock() {
                    l.push(head.to_ascii_lowercase());
                }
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
        Ok((url, seen))
    }

    fn cell(base: String, wire: Wire, auth: Auth) -> Cell {
        Cell {
            name: "c".into(),
            wire,
            base_url: base,
            auth,
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::Reasoning::default(),
        }
    }

    fn keyed() -> Auth {
        Auth::Key {
            env: "PLASMA_TEST_UNSET".into(),
            header: None,
        }
    }

    fn ids(list: &[Listed]) -> Vec<&str> {
        list.iter().map(|m| m.id.as_str()).collect()
    }

    fn requests(seen: &Seen) -> Vec<String> {
        seen.lock().map(|l| l.clone()).unwrap_or_default()
    }

    #[tokio::test]
    async fn anthropic_pages_with_after_id_and_reads_its_limits() -> Test {
        let (url, seen) = serve(vec![
            (
                "GET /v1/models?limit=1000&after_id=b",
                json!({ "data": [{ "id": "c", "max_input_tokens": 1000000, "max_tokens": 128000 }], "has_more": false, "last_id": "c" }),
            ),
            (
                "GET /v1/models?limit=1000",
                json!({ "data": [{ "id": "a" }, { "id": "b" }], "has_more": true, "last_id": "b" }),
            ),
        ])
        .await?;
        let c = cell(format!("{url}/v1"), Wire::Anthropic, keyed());
        let got = fetch(
            &crate::http_client()?,
            &c,
            Some(&Key::new("sk")),
            "api.anthropic.com",
        )
        .await?;
        assert_eq!(ids(&got), ["a", "b", "c"]);
        assert_eq!(got[2].context, Some(1_000_000));
        assert_eq!(got[2].output, Some(128_000));
        let r = requests(&seen);
        assert!(r[0].contains("x-api-key: sk") && r[0].contains("anthropic-version: 2023-06-01"));
        Ok(())
    }

    #[tokio::test]
    async fn gemini_uses_the_native_list_and_keeps_generate_content_models() -> Test {
        let (url, seen) = serve(vec![
            (
                "GET /v1beta/models?pageSize=1000&pageToken=next",
                json!({ "models": [{ "name": "models/gemini-pro", "supportedGenerationMethods": ["generateContent"], "inputTokenLimit": 1048576, "outputTokenLimit": 65536 }] }),
            ),
            (
                "GET /v1beta/models?pageSize=1000&pageToken=",
                json!({ "models": [
                    { "name": "models/gemini-flash", "supportedGenerationMethods": ["generateContent", "countTokens"] },
                    { "name": "models/text-embedding-004", "supportedGenerationMethods": ["embedContent"] }
                ], "nextPageToken": "next" }),
            ),
        ])
        .await?;
        let c = cell(format!("{url}/v1beta/openai"), Wire::OpenaiChat, keyed());
        let got = fetch(
            &crate::http_client()?,
            &c,
            Some(&Key::new("g")),
            "generativelanguage.googleapis.com",
        )
        .await?;
        assert_eq!(ids(&got), ["gemini-flash", "gemini-pro"]);
        assert_eq!(
            (got[1].context, got[1].output),
            (Some(1_048_576), Some(65_536))
        );
        let r = requests(&seen);
        assert!(r[0].contains("x-goog-api-key: g") && !r[0].contains("authorization"));
        Ok(())
    }

    #[tokio::test]
    async fn openrouter_keeps_tool_models_across_pages() -> Test {
        let (url, _) = serve(vec![
            (
                "GET /api/v1/models?limit=1000&offset=2",
                json!({ "data": [{ "id": "c/z", "supported_parameters": ["tools"] }], "total_count": 3 }),
            ),
            (
                "GET /api/v1/models?limit=1000&offset=0",
                json!({ "data": [
                    { "id": "a/x", "supported_parameters": ["tools", "temperature"], "architecture": { "output_modalities": ["text"] }, "context_length": 200000, "top_provider": { "max_completion_tokens": 8192 } },
                    { "id": "b/y", "supported_parameters": ["temperature"] }
                ], "total_count": 3 }),
            ),
        ])
        .await?;
        let c = cell(format!("{url}/api/v1"), Wire::OpenaiChat, keyed());
        let got = fetch(&crate::http_client()?, &c, None, "openrouter.ai").await?;
        assert_eq!(ids(&got), ["a/x", "c/z"]);
        assert_eq!((got[0].context, got[0].output), (Some(200_000), Some(8192)));
        Ok(())
    }

    #[tokio::test]
    async fn mistral_groq_and_deepseek_read_their_documented_fields() -> Test {
        let (url, _) = serve(vec![
            ("GET /v1/models", json!({ "data": [
                { "id": "large", "capabilities": { "completion_chat": true, "function_calling": true }, "max_context_length": 131072 },
                { "id": "embed", "capabilities": { "completion_chat": false, "function_calling": false } },
                { "id": "old", "capabilities": { "completion_chat": true, "function_calling": true }, "archived": true },
                { "id": "on", "active": true, "context_window": 131072, "max_completion_tokens": 32768 },
                { "id": "off", "active": false },
                { "id": "whisper-large-v3", "active": true }
            ] })),
            ("GET /models", json!({ "data": [
                { "id": "deepseek-chat", "output_modalities": ["text"], "context_window": 128000, "max_output_tokens": 8192 }
            ] })),
        ])
        .await?;
        let http = crate::http_client()?;
        let c = cell(format!("{url}/v1"), Wire::OpenaiChat, keyed());
        let mistral = fetch(&http, &c, None, "api.mistral.ai").await?;
        assert_eq!(ids(&mistral), ["large"]);
        assert_eq!(mistral[0].context, Some(131_072));
        let groq = fetch(&http, &c, None, "api.groq.com").await?;
        assert_eq!(ids(&groq), ["large", "old", "on"]);
        assert_eq!(groq[2].output, Some(32_768));
        let deepseek = fetch(&http, &c, None, "api.deepseek.com").await?;
        assert_eq!(ids(&deepseek), ["deepseek-chat"]);
        assert_eq!(deepseek[0].output, Some(8192));
        Ok(())
    }

    #[tokio::test]
    async fn xai_lists_language_models_with_the_context_from_models() -> Test {
        let (url, _) = serve(vec![
            ("GET /v1/language-models", json!({ "models": [{ "id": "grok", "output_modalities": ["text"] }] })),
            ("GET /v1/models", json!({ "data": [{ "id": "grok", "context_length": 256000 }, { "id": "grok-imagine" }] })),
        ])
        .await?;
        let c = cell(format!("{url}/v1"), Wire::OpenaiChat, keyed());
        let got = fetch(&crate::http_client()?, &c, None, "api.x.ai").await?;
        assert_eq!(
            got,
            [Listed {
                id: "grok".into(),
                context: Some(256_000),
                output: None,
                levels: None
            }]
        );
        Ok(())
    }

    #[tokio::test]
    async fn opencode_go_keeps_tool_models_this_wire_serves() -> Test {
        let (url, seen) = serve(vec![("GET /inference/go/v1/models", json!({ "data": [
            { "id": "kimi", "type": "chat", "capabilities": { "tools": { "supported": true } }, "limit": { "context": 262144, "output": 32768 }, "api": { "chat-completions": {} } },
            { "id": "claude", "type": "chat", "capabilities": { "tools": { "supported": true } }, "api": { "messages": {} } },
            { "id": "notools", "type": "chat", "capabilities": { "tools": { "supported": false } }, "api": { "chat-completions": {} } }
        ] }))])
        .await?;
        let c = cell(
            format!("{url}/inference/go/openai/v1"),
            Wire::OpenaiChat,
            keyed(),
        );
        let got = fetch(
            &crate::http_client()?,
            &c,
            Some(&Key::new("oc")),
            "opencode.ai",
        )
        .await?;
        assert_eq!(
            got,
            [Listed {
                id: "kimi".into(),
                context: Some(262_144),
                output: Some(32_768),
                levels: None
            }]
        );
        assert!(requests(&seen)[0].contains("authorization: bearer oc"));
        Ok(())
    }

    #[tokio::test]
    async fn ollama_keeps_models_whose_capabilities_include_tools() -> Test {
        let (url, _) = serve(vec![
            ("GET /api/tags", json!({ "models": [{ "name": "qwen3" }, { "name": "nomic-embed" }] })),
            ("POST /api/show", json!({ "capabilities": ["completion", "tools"], "model_info": { "qwen3.context_length": 40960 } })),
        ])
        .await?;
        let c = cell(format!("{url}/v1"), Wire::OpenaiChat, Auth::None);
        let got = fetch(&crate::http_client()?, &c, None, "localhost:11434").await?;
        assert_eq!(ids(&got), ["qwen3", "nomic-embed"]);
        assert_eq!(got[0].context, Some(40_960));
        Ok(())
    }

    #[tokio::test]
    async fn lm_studio_and_chatgpt_and_a_compatible_server() -> Test {
        let (url, seen) = serve(vec![
            ("GET /api/v1/models", json!({ "models": [
                { "type": "llm", "key": "qwen", "max_context_length": 32768 },
                { "type": "embedding", "key": "nomic" }
            ] })),
            ("GET /v1/models?client_version=", json!({ "models": [
                { "slug": "b", "visibility": "list", "priority": 2 },
                { "slug": "a", "visibility": "list", "priority": 1, "context_window": 272000 },
                { "slug": "hidden", "visibility": "hide", "priority": 0 }
            ] })),
            ("GET /v1/models", json!({ "data": [{ "id": "gpt-x" }, { "id": "text-embedding-3-small" }, { "id": "tts-1" }] })),
        ])
        .await?;
        let http = crate::http_client()?;
        let lms = fetch(
            &http,
            &cell(format!("{url}/v1"), Wire::OpenaiChat, Auth::None),
            None,
            "localhost:1234",
        )
        .await?;
        assert_eq!(
            lms,
            [Listed {
                id: "qwen".into(),
                context: Some(32_768),
                output: None,
                levels: None
            }]
        );
        let chatgpt = cell(format!("{url}/v1"), Wire::OpenaiResponses, Auth::ChatGpt);
        let got = fetch(&http, &chatgpt, Some(&Key::new("tok")), "chatgpt.com").await?;
        assert_eq!(ids(&got), ["a", "b"]);
        assert_eq!(got[0].context, Some(272_000));
        assert!(
            requests(&seen)
                .iter()
                .any(|r| r.contains("originator: opencode"))
        );
        let compat = fetch(
            &http,
            &cell(format!("{url}/v1"), Wire::OpenaiChat, keyed()),
            None,
            "api.openai.com",
        )
        .await?;
        assert_eq!(ids(&compat), ["gpt-x"]);
        Ok(())
    }
}
