//! Image generation over the providers' own image endpoints.
//!
//! - OpenAI: `POST {base}/images/generations` (`gpt-image-*`, `dall-e-*`).
//!   https://platform.openai.com/docs/api-reference/images/create
//! - Gemini image models: `POST {base}/models/<id>:generateContent` with
//!   `responseModalities: ["TEXT", "IMAGE"]`; the image is an `inlineData` part.
//! - Imagen: `POST {base}/models/<id>:predict`.
//!   https://ai.google.dev/gemini-api/docs/image-generation

use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::error::Error;
use crate::provider::{Auth, Key, Provider, Wire};
use crate::stream::authorize;

/// The shape asked for; each API spells it its own way.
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

    fn ratio(self) -> &'static str {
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
    /// `image/png` unless the provider said otherwise.
    pub mime: String,
    /// Text the model returned with the image, such as a revised prompt.
    pub note: Option<String>,
}

impl Image {
    /// The file extension for `mime`.
    pub fn extension(&self) -> &'static str {
        match self.mime.as_str() {
            "image/jpeg" | "image/jpg" => "jpg",
            "image/webp" => "webp",
            _ => "png",
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(180);

/// Generates one image of `prompt` with `model` on `provider`.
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
            "the ChatGPT subscription has no image endpoint; use an `openai` API key or `gemini`"
                .into(),
        ));
    }
    let base = provider.base_url.trim_end_matches('/');
    let id = model.strip_prefix("models/").unwrap_or(model);
    let (url, body) = request(provider.wire, base, id, prompt, aspect)?;
    let mut rb = http.post(url).timeout(TIMEOUT).json(&body);
    rb = match (provider.wire, key, &provider.auth) {
        (Wire::Gemini, Some(k), Auth::Key { header: None, .. } | Auth::None) => {
            let mut rb = rb.header("x-goog-api-key", k.secret.as_str());
            for (k, v) in &provider.headers {
                rb = rb.header(k.as_str(), v.as_str());
            }
            rb
        }
        _ => authorize(rb, provider, key),
    };
    let res = rb.send().await?;
    let status = res.status().as_u16();
    if !res.status().is_success() {
        let body: String = res.text().await.unwrap_or_default().chars().take(2000).collect();
        return Err(Error::Http {
            status,
            body,
            retry_after: None,
        });
    }
    let v: Value = res.json().await?;
    parse(provider.wire, id, &v)
}

fn imagen(id: &str) -> bool {
    id.starts_with("imagen")
}

fn request(
    wire: Wire,
    base: &str,
    id: &str,
    prompt: &str,
    aspect: Aspect,
) -> Result<(String, Value), Error> {
    Ok(match wire {
        Wire::Gemini if imagen(id) => (
            format!("{base}/models/{id}:predict"),
            json!({
                "instances": [{ "prompt": prompt }],
                "parameters": { "sampleCount": 1, "aspectRatio": aspect.ratio() },
            }),
        ),
        Wire::Gemini => (
            format!("{base}/models/{id}:generateContent"),
            json!({
                "contents": [{ "role": "user", "parts": [{ "text": prompt }] }],
                "generationConfig": {
                    "responseModalities": ["TEXT", "IMAGE"],
                    "imageConfig": { "aspectRatio": aspect.ratio() },
                },
            }),
        ),
        Wire::OpenaiChat | Wire::OpenaiResponses => {
            let mut body = json!({ "model": id, "prompt": prompt, "n": 1, "size": aspect.openai() });
            // dall-e answers with a URL unless asked; gpt-image always sends base64.
            if id.starts_with("dall-e") {
                body["response_format"] = json!("b64_json");
                if aspect != Aspect::Square {
                    body["size"] = json!(match aspect {
                        Aspect::Landscape => "1792x1024",
                        _ => "1024x1792",
                    });
                }
            }
            (format!("{base}/images/generations"), body)
        }
        Wire::Anthropic => {
            return Err(Error::Provider(
                "Anthropic has no image generation; use an `openai` or `gemini` model".into(),
            ));
        }
    })
}

fn decode(b64: &str) -> Result<Vec<u8>, Error> {
    STANDARD
        .decode(b64.trim())
        .map_err(|e| Error::Decode(format!("image is not base64: {e}")))
}

fn parse(wire: Wire, id: &str, v: &Value) -> Result<Image, Error> {
    let missing = || {
        let why = v
            .pointer("/candidates/0/finishReason")
            .or_else(|| v.pointer("/promptFeedback/blockReason"))
            .and_then(Value::as_str)
            .map_or_else(String::new, |r| format!(" ({})", r.to_lowercase()));
        Error::Decode(format!("the response held no image{why}"))
    };
    match wire {
        Wire::Gemini if imagen(id) => {
            let p = v.pointer("/predictions/0").ok_or_else(missing)?;
            let b64 = p["bytesBase64Encoded"].as_str().ok_or_else(missing)?;
            Ok(Image {
                bytes: decode(b64)?,
                mime: p["mimeType"].as_str().unwrap_or("image/png").to_owned(),
                note: None,
            })
        }
        Wire::Gemini => {
            let parts = v
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
                .ok_or_else(missing)?;
            let note: String = parts
                .iter()
                .filter_map(|p| p["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            let data = parts
                .iter()
                .find_map(|p| p.get("inlineData").or_else(|| p.get("inline_data")))
                .ok_or_else(missing)?;
            Ok(Image {
                bytes: decode(data["data"].as_str().ok_or_else(missing)?)?,
                mime: data["mimeType"]
                    .as_str()
                    .or_else(|| data["mime_type"].as_str())
                    .unwrap_or("image/png")
                    .to_owned(),
                note: Some(note).filter(|n| !n.trim().is_empty()),
            })
        }
        _ => {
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nfake";

    fn b64() -> String {
        STANDARD.encode(PNG)
    }

    #[test]
    fn openai_asks_for_a_sized_image_and_reads_base64() -> Result<(), Error> {
        let (url, body) = request(
            Wire::OpenaiResponses,
            "https://api.openai.com/v1",
            "gpt-image-1",
            "a fox",
            Aspect::Landscape,
        )?;
        assert_eq!(url, "https://api.openai.com/v1/images/generations");
        assert_eq!(body["size"], "1536x1024");
        assert!(body.get("response_format").is_none());
        let img = parse(
            Wire::OpenaiResponses,
            "gpt-image-1",
            &json!({ "data": [{ "b64_json": b64(), "revised_prompt": "a red fox" }] }),
        )?;
        assert_eq!(img.bytes, PNG);
        assert_eq!(img.note.as_deref(), Some("a red fox"));
        assert_eq!(img.extension(), "png");
        Ok(())
    }

    #[test]
    fn dall_e_needs_base64_asked_for() -> Result<(), Error> {
        let (_, body) = request(Wire::OpenaiChat, "b", "dall-e-3", "x", Aspect::Portrait)?;
        assert_eq!(body["response_format"], "b64_json");
        assert_eq!(body["size"], "1024x1792");
        Ok(())
    }

    #[test]
    fn gemini_image_models_return_inline_data() -> Result<(), Error> {
        let (url, body) = request(
            Wire::Gemini,
            "https://generativelanguage.googleapis.com/v1beta",
            "gemini-2.5-flash-image",
            "a fox",
            Aspect::Square,
        )?;
        assert!(url.ends_with("/models/gemini-2.5-flash-image:generateContent"));
        assert_eq!(body["generationConfig"]["responseModalities"][1], "IMAGE");
        let img = parse(
            Wire::Gemini,
            "gemini-2.5-flash-image",
            &json!({ "candidates": [{ "content": { "parts": [
                { "text": "Here it is." },
                { "inlineData": { "mimeType": "image/jpeg", "data": b64() } }
            ]}}]}),
        )?;
        assert_eq!(img.bytes, PNG);
        assert_eq!(img.extension(), "jpg");
        assert_eq!(img.note.as_deref(), Some("Here it is."));
        Ok(())
    }

    #[test]
    fn imagen_uses_predict() -> Result<(), Error> {
        let (url, body) = request(Wire::Gemini, "b", "imagen-4.0-generate-001", "x", Aspect::Landscape)?;
        assert_eq!(url, "b/models/imagen-4.0-generate-001:predict");
        assert_eq!(body["parameters"]["aspectRatio"], "16:9");
        let img = parse(
            Wire::Gemini,
            "imagen-4.0-generate-001",
            &json!({ "predictions": [{ "bytesBase64Encoded": b64(), "mimeType": "image/png" }] }),
        )?;
        assert_eq!(img.bytes, PNG);
        Ok(())
    }

    #[test]
    fn a_refusal_names_its_reason() {
        let err = parse(
            Wire::Gemini,
            "gemini-2.5-flash-image",
            &json!({ "candidates": [{ "finishReason": "IMAGE_SAFETY" }] }),
        )
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
        assert!(err.contains("image_safety"), "{err}");
    }

    #[test]
    fn anthropic_has_no_image_endpoint() {
        assert!(request(Wire::Anthropic, "b", "claude", "x", Aspect::Square).is_err());
    }

    #[test]
    fn aspects_parse_from_words_and_ratios() {
        assert_eq!(Aspect::parse("16:9"), Some(Aspect::Landscape));
        assert_eq!(Aspect::parse("Portrait"), Some(Aspect::Portrait));
        assert_eq!(Aspect::parse("huge"), None);
    }

    #[tokio::test]
    async fn generate_image_round_trips_openai_and_gemini_http_endpoints()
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
            "candidates": [{ "content": { "parts": [
                { "inlineData": { "mimeType": "image/png", "data": b64() } }
            ]}}]
        }))
        .await?;
        let gemini = Provider {
            name: "gemini".into(),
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
        let img2 = generate_image(
            &http,
            &gemini,
            Some(&key),
            "gemini-2.5-flash-image",
            "fox",
            Aspect::Landscape,
        )
        .await?;
        let raw_gemini = gemini_srv.await??.to_lowercase();
        assert!(raw_gemini.starts_with("post /v1/models/gemini-2.5-flash-image:generatecontent "));
        assert!(raw_gemini.contains("x-goog-api-key: secret-key"));
        assert!(!raw_gemini.contains("authorization:"));
        assert_eq!(img2.bytes, PNG);
        Ok(())
    }
}
