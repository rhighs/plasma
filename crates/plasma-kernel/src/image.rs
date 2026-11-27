//! The `image` tool: generates one image via OpenAI (`/images/generations`) or
//! Gemini (`generateContent` / Imagen `:predict`) and saves it in the working
//! tree. Available automatically when `image_model` is set or when `gemini` or
//! `openai` credentials are present. Saving asks under the `write` tool's rules.

use std::path::{Component, Path, PathBuf};

use plasma_provider::{Aspect, Auth, Tool, Wire};
use plasma_tools::{Ctx, Error, Output};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Kernel, Session};

pub(crate) const NAME: &str = "image";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Generate an image via OpenAI or Gemini and save it to `path` (relative to the working directory).".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "prompt": { "type": "string" },
                "path": { "type": "string", "description": "e.g. assets/hero.png" },
                "aspect": { "enum": ["square", "landscape", "portrait"] },
                "model": { "type": "string", "description": "Optional <provider>/<model>, e.g. openai/gpt-image-1 or gemini/gemini-2.5-flash-image" }
            },
            "required": ["prompt", "path"],
            "additionalProperties": false
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Call {
    prompt: String,
    path: String,
    aspect: Option<String>,
    model: Option<String>,
}

/// `path` under `cwd`, refusing absolute paths and `..` so a generated file
/// cannot land outside the working tree.
fn target(cwd: &Path, path: &str) -> Result<PathBuf, Error> {
    let p = Path::new(path.trim());
    if p.as_os_str().is_empty()
        || p.is_absolute()
        || p.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(Error::Args(
            "path must be relative to the working directory, without `..`".into(),
        ));
    }
    Ok(cwd.join(p))
}

impl Kernel {
    /// Resolves the default `<provider>/<model>` for image generation:
    /// `cfg.image_model` first, else matches the session's active provider when
    /// it supports images, else falls back to `gemini` or `openai` when keyed.
    pub(crate) fn default_image_model(&self, s0: Option<&Session>) -> Option<String> {
        if let Some(m) = &self.inner.cfg.image_model {
            return Some(m.clone());
        }
        let providers = self.providers();
        let cred = &self.inner.cfg.cred_dir;
        let default_for = |p: &plasma_provider::Provider| -> Option<String> {
            if p.auth == Auth::ChatGpt || !p.has_credentials(cred) {
                return None;
            }
            match p.wire {
                Wire::Gemini => Some(format!("{}/gemini-2.5-flash-image", p.name)),
                Wire::OpenaiChat | Wire::OpenaiResponses if p.name == "openai" => {
                    Some(format!("{}/gpt-image-1", p.name))
                }
                _ => None,
            }
        };
        if let Some(active_prov) = s0
            .and_then(|s| self.selected_for(s).ok().flatten())
            .and_then(|m| m.split_once('/').map(|(n, _)| n.to_owned()))
            && let Some(p) = providers.iter().find(|p| p.name == active_prov)
            && let Some(m) = default_for(p)
        {
            return Some(m);
        }
        for preferred in ["gemini", "openai"] {
            if let Some(p) = providers.iter().find(|p| p.name == preferred)
                && let Some(m) = default_for(p)
            {
                return Some(m);
            }
        }
        providers.iter().find_map(default_for)
    }

    pub(crate) async fn image_tool(
        &self,
        sid: &str,
        ctx: &Ctx,
        input: Value,
    ) -> Result<Output, Error> {
        let call: Call = serde_json::from_value(input)
            .map_err(|_| Error::Args("use prompt, path and optional aspect, model".into()))?;
        if call.prompt.trim().is_empty() {
            return Err(Error::Args("prompt is empty".into()));
        }
        let aspect = match call.aspect.as_deref() {
            None => Aspect::default(),
            Some(a) => Aspect::parse(a)
                .ok_or_else(|| Error::Args("aspect is square, landscape or portrait".into()))?,
        };
        let session = self.session(sid).ok();
        let model = call
            .model
            .filter(|m| !m.trim().is_empty())
            .or_else(|| self.default_image_model(session.as_ref()))
            .ok_or_else(|| {
                Error::Denied(
                    "no image provider configured; set OPENAI_API_KEY, GEMINI_API_KEY, or image_model in config.toml".into(),
                )
            })?;
        let (name, id) = model.split_once('/').ok_or_else(|| {
            Error::Args(format!(
                "image model `{model}` must be <provider>/<model>"
            ))
        })?;
        let provider = self
            .providers()
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| Error::Failed(format!("unknown provider `{name}`")))?;
        let mut path = target(&ctx.cwd, &call.path)?;
        plasma_tools::permit(ctx, "write", &path.to_string_lossy()).await?;
        let key = plasma_provider::key(&self.inner.http, &provider, &self.inner.cfg.cred_dir)
            .await
            .map_err(|e| Error::Failed(e.to_string()))?;
        let img = tokio::select! {
            () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
            r = plasma_provider::generate_image(&self.inner.http, &provider, key.as_ref(), id, &call.prompt, aspect) => {
                r.map_err(|e| Error::Failed(e.to_string()))?
            }
        };
        if path.extension().is_none() {
            path.set_extension(img.extension());
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| Error::Failed(format!("{}: {e}", dir.display())))?;
        }
        std::fs::write(&path, &img.bytes)
            .map_err(|e| Error::Failed(format!("{}: {e}", path.display())))?;
        let shown = path
            .strip_prefix(&ctx.cwd)
            .unwrap_or(&path)
            .display()
            .to_string();
        let mut text = format!(
            "Saved {shown} ({} KB, {}, {model})",
            img.bytes.len().div_ceil(1024),
            img.mime
        );
        if let Some(n) = &img.note {
            text.push_str(&format!("\n{}", n.chars().take(500).collect::<String>()));
        }
        Ok(Output {
            text,
            metadata: json!({ "path": path, "bytes": img.bytes.len(), "mime": img.mime, "model": model }),
            ..Output::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images_stay_inside_the_working_tree() {
        let cwd = Path::new("/work");
        assert_eq!(
            target(cwd, "assets/a.png").ok(),
            Some(PathBuf::from("/work/assets/a.png"))
        );
        assert!(target(cwd, "/etc/a.png").is_err());
        assert!(target(cwd, "../a.png").is_err());
        assert!(target(cwd, " ").is_err());
    }
}
