//! The `image` tool: generates one image via OpenAI (`/images/generations`)
//! and saves it in the working tree. Available automatically when `image_model`
//! is set or when `openai` credentials are present. Saving asks under the
//! `write` tool's rules.

use std::path::{Component, Path, PathBuf};

use plasma_provider::{Aspect, Auth, Tool};
use plasma_tools::{Ctx, Error, Output};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Kernel, Session};

pub(crate) const NAME: &str = "image";

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.into(),
        description: "Generate an image via an OpenAI-compatible image endpoint and save it to `path` (relative to the working directory).".into(),
        schema: json!({
            "type": "object",
            "properties": {
                "prompt": { "type": "string" },
                "path": { "type": "string", "description": "e.g. assets/hero.png" },
                "aspect": { "enum": ["square", "landscape", "portrait"] },
                "model": { "type": "string", "description": "Optional <provider>/<model>, e.g. openai/gpt-image-1" }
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

struct ResolvedTarget {
    path: PathBuf,
    subject: String,
}

fn subject(p: &Path) -> String {
    let s = p.display().to_string();
    if cfg!(windows) {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return format!("//{}", rest.replace('\\', "/"));
        }
        return s.strip_prefix(r"\\?\").unwrap_or(&s).replace('\\', "/");
    }
    s
}

/// Like `canonicalize`, but keeps a missing tail and resolves dangling
/// symlinks so writing through them is checked against their real destination.
fn follow(abs: &Path, hops: u8) -> Result<PathBuf, Error> {
    let mut path = PathBuf::new();
    let mut parts = abs.components();
    while let Some(part) = parts.next() {
        if part == Component::ParentDir && path.metadata().is_ok_and(|m| !m.is_dir()) {
            path.push(part);
            path.extend(parts);
            return Ok(path);
        }
        path.push(part);
        match std::fs::canonicalize(&path) {
            Ok(found) => path = found,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                if let Ok(to) = std::fs::read_link(&path) {
                    if hops == 0 {
                        return Err(Error::Denied("image path symlink loop".into()));
                    }
                    let dir = path.parent().unwrap_or(Path::new("/"));
                    path = follow(&dir.join(to), hops - 1)?;
                } else if part == Component::ParentDir {
                    path.pop();
                    path.pop();
                }
            }
            Err(_) => {
                path.extend(parts);
                break;
            }
        }
    }
    Ok(path)
}

/// `path` under `cwd`, following symlinks (including dangling ones) and
/// confining the resolved destination inside `root`.
fn resolve_target(
    root: &Path,
    cwd: &Path,
    path: &Path,
    confine_writes: bool,
) -> Result<ResolvedTarget, Error> {
    let real_root = follow(root, 40)?;
    let outside_err = || {
        if confine_writes {
            Error::Denied(format!(
                "write outside worktree {} is not allowed; save images inside your worktree",
                subject(&real_root)
            ))
        } else {
            Error::Denied("image path resolves outside the working tree".into())
        }
    };
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        if confine_writes && !path.as_os_str().is_empty() {
            let abs = follow(&cwd.join(path), 40)?;
            let unresolved = abs.components().any(|c| matches!(c, Component::ParentDir));
            if unresolved || abs.strip_prefix(&real_root).is_err() {
                return Err(outside_err());
            }
        }
        return Err(Error::Args(
            "path must be relative to the working directory, without `..`".into(),
        ));
    }
    let abs = follow(&cwd.join(path), 40)?;
    if abs.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(outside_err());
    }
    let rel = abs.strip_prefix(&real_root).map_err(|_| outside_err())?;
    if rel.as_os_str().is_empty() {
        return Err(Error::Args("path must name a file".into()));
    }
    let subject = subject(rel);
    Ok(ResolvedTarget { path: abs, subject })
}

fn with_extension(raw: &str, ext: &str) -> PathBuf {
    let mut p = PathBuf::from(raw);
    if p.extension().is_none() && p.file_name().is_some() {
        p.set_extension(ext);
    }
    p
}

impl Kernel {
    /// Resolves the default `<provider>/<model>` for image generation:
    /// `cfg.image_model` first, else `openai/gpt-image-1` when `openai` is keyed.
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
            (p.name == "openai").then(|| format!("{}/gpt-image-1", p.name))
        };
        if let Some(active_prov) = s0
            .and_then(|s| self.selected_for(s).ok().flatten())
            .and_then(|m| m.split_once('/').map(|(n, _)| n.to_owned()))
            && let Some(p) = providers.iter().find(|p| p.name == active_prov)
            && let Some(m) = default_for(p)
        {
            return Some(m);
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
                    "no image provider configured; set OPENAI_API_KEY or image_model in config.toml".into(),
                )
            })?;
        let (name, id) = model.split_once('/').ok_or_else(|| {
            Error::Args(format!("image model `{model}` must be <provider>/<model>"))
        })?;
        let provider = self
            .providers()
            .into_iter()
            .find(|p| p.name == name)
            .ok_or_else(|| Error::Failed(format!("unknown provider `{name}`")))?;
        let raw = call.path.trim();
        let had_ext = Path::new(raw).extension().is_some();
        let initial_rel = if had_ext {
            PathBuf::from(raw)
        } else {
            with_extension(raw, "png")
        };
        let mut resolved = resolve_target(&ctx.root, &ctx.cwd, &initial_rel, ctx.confine_writes)?;
        let key = plasma_provider::key(&self.inner.http, &provider, &self.inner.cfg.cred_dir)
            .await
            .map_err(|e| Error::Failed(e.to_string()))?;
        let img = tokio::select! {
            () = ctx.cancel.cancelled() => return Err(Error::Cancelled),
            r = plasma_provider::generate_image(&self.inner.http, &provider, key.as_ref(), id, &call.prompt, aspect) => {
                r.map_err(|e| Error::Failed(e.to_string()))?
            }
        };
        if !had_ext && img.extension() != "png" {
            let final_rel = with_extension(raw, img.extension());
            resolved = resolve_target(&ctx.root, &ctx.cwd, &final_rel, ctx.confine_writes)?;
        }
        let path = resolved.path;
        if let Some(dir) = path.parent() {
            tokio::fs::create_dir_all(dir)
                .await
                .map_err(|e| Error::Failed(format!("{}: {e}", dir.display())))?;
        }
        tokio::fs::write(&path, &img.bytes)
            .await
            .map_err(|e| Error::Failed(format!("{}: {e}", path.display())))?;
        let shown = resolved.subject;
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
    fn images_stay_inside_the_working_tree() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let ok = resolve_target(&root, &root, Path::new("assets/a.png"), false)?;
        assert_eq!(ok.path, root.join("assets/a.png"));
        assert_eq!(ok.subject, "assets/a.png");
        assert!(resolve_target(&root, &root, Path::new("/etc/a.png"), false).is_err());
        assert!(resolve_target(&root, &root, Path::new("../a.png"), false).is_err());
        assert!(resolve_target(&root, &root, Path::new(""), false).is_err());

        for bad in [Path::new("/etc/a.png"), Path::new("../a.png")] {
            let err = resolve_target(&root, &root, bad, true)
                .err()
                .ok_or("expected confinement error")?;
            assert!(
                matches!(&err, Error::Denied(msg) if msg.contains("write outside worktree") && msg.contains(&root.display().to_string())),
                "{err}"
            );
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn image_target_rejects_symlink_and_dangling_symlink_escapes()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let base = dir.path().canonicalize()?;
        let root = base.join("work");
        let outside = base.join("outside");
        std::fs::create_dir_all(&root)?;
        std::fs::create_dir_all(&outside)?;
        symlink(&outside, root.join("linkdir"))?;
        symlink(outside.join("pwn.png"), root.join("dangling.png"))?;

        for confine in [false, true] {
            assert!(matches!(
                resolve_target(&root, &root, Path::new("linkdir/a.png"), confine),
                Err(Error::Denied(_))
            ));
            assert!(matches!(
                resolve_target(&root, &root, Path::new("dangling.png"), confine),
                Err(Error::Denied(_))
            ));
        }
        Ok(())
    }
}
