use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::error::Error;
use crate::provider::{Auth, Key, Provider};
use crate::stream::{authorize, endpoint_url, read_capped_text};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Aspect {
    #[default]
    Square,
    Landscape,
    Portrait,
}

impl Aspect {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "square" | "1:1" => Some(Self::Square),
            "landscape" | "wide" | "16:9" | "3:2" => Some(Self::Landscape),
            "portrait" | "tall" | "9:16" | "2:3" => Some(Self::Portrait),
            _ => None,
        }
    }

    fn openai(self) -> &'static str {
        match self {
            Self::Square => "1024x1024",
            Self::Landscape => "1536x1024",
            Self::Portrait => "1024x1536",
        }
    }

    fn gemini(self) -> &'static str {
        match self {
            Self::Square => "1:1",
            Self::Landscape => "16:9",
            Self::Portrait => "9:16",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub bytes: Vec<u8>,
    pub mime: String,
    pub note: Option<String>,
}

impl Image {
    pub fn extension(&self) -> &'static str {
        match self.mime.as_str() {
            "image/jpeg" | "image/jpg" => "jpg",
            "image/webp" => "webp",
            _ => "png",
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(180);

pub async fn generate_image(
    http: &reqwest::Client,
    provider: &Provider,
    key: Option<&Key>,
    model: &str,
    prompt: &str,
    aspect: Aspect,
) -> Result<Image, Error> {
    if provider.auth == Auth::ChatGpt {
        return Err(Error::Provider(
            "the ChatGPT subscription has no image endpoint; use an `openai` API key".into(),
        ));
    }
    let wire = provider.wire_of(model);
    let (url, body) = if wire == crate::provider::Wire::Gemini {
        gemini_request(&provider.base_url, model, prompt, aspect)
    } else {
        request(&provider.base_url, model, prompt, aspect)
    };
    let rb = authorize(
        http.post(url).timeout(TIMEOUT).json(&body),
        provider,
        key,
        wire,
    );
    let res = rb.send().await?;
    let status = res.status().as_u16();
    if !res.status().is_success() {
        let body = read_capped_text(res, 8000, 2000, TIMEOUT).await;
        return Err(Error::Http {
            status,
            body,
            retry_after: None,
        });
    }
    let v: Value = res.json().await?;
    if wire == crate::provider::Wire::Gemini {
        parse_gemini(&v)
    } else {
        parse(&v)
    }
}

fn gemini_request(base: &str, id: &str, prompt: &str, aspect: Aspect) -> (String, Value) {
    let model = id.strip_prefix("models/").unwrap_or(id);
    let body = json!({
        "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
        "generationConfig": {
            "responseModalities": ["IMAGE"],
            "imageConfig": { "aspectRatio": aspect.gemini() }
        }
    });
    (
        endpoint_url(base, &format!("/models/{model}:generateContent")),
        body,
    )
}

fn parse_gemini(v: &Value) -> Result<Image, Error> {
    let parts = v
        .pointer("/candidates/0/content/parts")
        .and_then(Value::as_array)
        .ok_or_else(|| Error::Decode("the response held no image".into()))?;
    let mut note: Option<String> = None;
    let mut found: Option<(&str, &str)> = None;
    for part in parts {
        if part.get("thought").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        if found.is_none()
            && let Some(inline) = part.get("inlineData").or_else(|| part.get("inline_data"))
            && let Some(data) = inline.get("data").and_then(Value::as_str)
        {
            let mime = inline
                .get("mimeType")
                .or_else(|| inline.get("mime_type"))
                .and_then(Value::as_str)
                .unwrap_or("image/png");
            found = Some((data, mime));
        }
        if note.is_none()
            && let Some(text) = part.get("text").and_then(Value::as_str)
            && !text.trim().is_empty()
        {
            note = Some(text.trim().to_owned());
        }
    }
    let (data, mime) = found.ok_or_else(|| Error::Decode("the response held no image".into()))?;
    Ok(Image {
        bytes: decode(data)?,
        mime: mime.to_owned(),
        note,
    })
}

fn request(base: &str, id: &str, prompt: &str, aspect: Aspect) -> (String, Value) {
    let mut body = json!({ "model": id, "prompt": prompt, "n": 1, "size": aspect.openai() });
    if id.starts_with("dall-e") {
        body["response_format"] = json!("b64_json");
        if aspect != Aspect::Square {
            body["size"] = json!(match aspect {
                Aspect::Landscape => "1792x1024",
                _ => "1024x1792",
            });
        }
    }
    (endpoint_url(base, "/images/generations"), body)
}

fn decode(b64: &str) -> Result<Vec<u8>, Error> {
    STANDARD
        .decode(b64.trim())
        .map_err(|e| Error::Decode(format!("image is not base64: {e}")))
}

fn parse(v: &Value) -> Result<Image, Error> {
    let missing = || Error::Decode("the response held no image".into());
    let d = v.pointer("/data/0").ok_or_else(missing)?;
    let b64 = d["b64_json"].as_str().ok_or_else(missing)?;
    let mime = match v["output_format"].as_str() {
        Some("jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        _ => "image/png",
    };
    Ok(Image {
        bytes: decode(b64)?,
        mime: mime.to_owned(),
        note: d["revised_prompt"].as_str().map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::Wire;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

    fn b64() -> String {
        STANDARD.encode(PNG)
    }

    #[test]
    fn openai_asks_for_a_sized_image_and_reads_base64() -> Result<(), Error> {
        let (url, body) = request(
            "https://api.openai.com/v1",
            "gpt-image-1",
            "a fox",
            Aspect::Landscape,
        );
        assert_eq!(url, "https://api.openai.com/v1/images/generations");
        assert_eq!(body["size"], "1536x1024");
        assert!(body.get("response_format").is_none());
        let img =
            parse(&json!({ "data": [{ "b64_json": b64(), "revised_prompt": "a red fox" }] }))?;
        assert_eq!(img.bytes, PNG);
        assert_eq!(img.note.as_deref(), Some("a red fox"));
        assert_eq!(img.extension(), "png");
        Ok(())
    }

    #[test]
    fn dall_e_needs_base64_asked_for() {
        let (_, body) = request("b", "dall-e-3", "x", Aspect::Portrait);
        assert_eq!(body["response_format"], "b64_json");
        assert_eq!(body["size"], "1024x1792");
    }

    #[test]
    fn aspects_parse_from_words_and_ratios() {
        assert_eq!(Aspect::parse("16:9"), Some(Aspect::Landscape));
        assert_eq!(Aspect::parse("Portrait"), Some(Aspect::Portrait));
        assert_eq!(Aspect::parse("huge"), None);
    }

    #[tokio::test]
    async fn generate_image_round_trips_openai_http_endpoint()
    -> Result<(), Box<dyn std::error::Error>> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let serve_once = |reply: Value| async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let addr = listener.local_addr()?;
            let handle = tokio::spawn(async move {
                let (mut sock, _) = listener.accept().await?;
                let mut buf = vec![0u8; 8192];
                let n = sock.read(&mut buf).await?;
                let raw = String::from_utf8_lossy(&buf[..n]).into_owned();
                let body = reply.to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                sock.write_all(resp.as_bytes()).await?;
                sock.shutdown().await?;
                Ok::<String, std::io::Error>(raw)
            });
            Ok::<_, std::io::Error>((format!("http://{addr}/v1"), handle))
        };

        let http = crate::stream::http_client()?;
        let key = Key::new("secret-key");

        let (openai_url, openai_srv) = serve_once(json!({
            "data": [{ "b64_json": b64(), "revised_prompt": "a crisp fox" }]
        }))
        .await?;
        let openai = Provider {
            name: "openai".into(),
            wire: Wire::OpenaiResponses,
            base_url: openai_url,
            auth: Auth::Key {
                env: "OPENAI_API_KEY".into(),
                header: None,
            },
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::provider::Reasoning::default(),
        };
        let img = generate_image(
            &http,
            &openai,
            Some(&key),
            "gpt-image-1",
            "fox",
            Aspect::Square,
        )
        .await?;
        let raw_openai = openai_srv.await??.to_lowercase();
        assert!(raw_openai.starts_with("post /v1/images/generations "));
        assert!(raw_openai.contains("authorization: bearer secret-key"));
        assert_eq!(img.bytes, PNG);
        assert_eq!(img.note.as_deref(), Some("a crisp fox"));

        let (gemini_url, gemini_srv) = serve_once(json!({
            "candidates": [{
                "content": {
                    "parts": [
                        { "text": "thinking", "thought": true },
                        { "inlineData": { "mimeType": "image/jpeg", "data": b64() } },
                        { "text": "a sunset fox" }
                    ]
                }
            }]
        }))
        .await?;
        let gemini = Provider {
            name: "google".into(),
            wire: Wire::Gemini,
            base_url: gemini_url,
            auth: Auth::Key {
                env: "GEMINI_API_KEY".into(),
                header: None,
            },
            headers: Vec::new(),
            models: Vec::new(),
            reasoning: crate::provider::Reasoning::default(),
        };
        let img = generate_image(
            &http,
            &gemini,
            Some(&key),
            "gemini-3.1-flash-image",
            "fox",
            Aspect::Landscape,
        )
        .await?;
        let raw_gemini = gemini_srv.await??;
        let lower = raw_gemini.to_ascii_lowercase();
        assert!(
            lower.starts_with("post /v1/models/gemini-3.1-flash-image:generatecontent "),
            "{raw_gemini}"
        );
        assert!(lower.contains("x-goog-api-key: secret-key"), "{raw_gemini}");
        let body: Value =
            serde_json::from_str(raw_gemini.split("\r\n\r\n").nth(1).ok_or("missing body")?)?;
        assert_eq!(
            body["generationConfig"]["responseModalities"],
            json!(["IMAGE"])
        );
        assert_eq!(
            body["generationConfig"]["imageConfig"]["aspectRatio"],
            "16:9"
        );
        assert_eq!(img.bytes, PNG);
        assert_eq!(img.mime, "image/jpeg");
        assert_eq!(img.extension(), "jpg");
        assert_eq!(img.note.as_deref(), Some("a sunset fox"));
        Ok(())
    }
}
