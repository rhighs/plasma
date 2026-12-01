//! The command and skill lists, `/name args`, and `[skills]` settings.

use std::path::Path;
use std::sync::Arc;

use crate::skills::{self, Index, Settings};
use plasma_protocol::{
    CommandInfo, Error as ProtocolError, SkillInfo, SkillSettings, SkillSettingsPatch,
};

use super::{App, bad_request, id, kernel_err};

pub(crate) async fn commands(app: &App, dir: &str) -> Vec<CommandInfo> {
    let idx = index(app, dir).await;
    idx.skills
        .iter()
        .filter(|s| s.user)
        .flat_map(|s| {
            std::iter::once(&s.name)
                .chain(&s.aliases)
                .map(|name| CommandInfo {
                    name: name.clone(),
                    description: (!s.description.is_empty()).then(|| s.description.clone()),
                    args: s.args.clone(),
                })
        })
        .collect()
}

pub(crate) async fn list(app: &App, dir: &str) -> Vec<SkillInfo> {
    let model = app.k.skill_settings().model;
    let idx = index(app, dir).await;
    idx.skills
        .iter()
        .zip(&idx.origins)
        .map(|(s, o)| SkillInfo {
            id: s.name.clone(),
            name: s.name.clone(),
            description: (!s.description.is_empty()).then(|| s.description.clone()),
            autoinvoke: model && s.model,
            user_invocable: s.user,
            scope: Some(o.scope().to_owned()),
            path: s.dir.to_string_lossy().into_owned(),
            args: s.args.clone(),
            plugin: s.plugin.as_ref().map(|p| p.name.clone()),
        })
        .collect()
}

pub(crate) async fn run_command(
    app: &App,
    sid: &str,
    name: &str,
    text: &str,
) -> Result<(), ProtocolError> {
    let name = name.trim_start_matches('/');
    if name.is_empty() {
        return Err(bad_request("name is required"));
    }
    app.k
        .command(sid, &id("inbox"), name, text)
        .await
        .map_err(kernel_err)?;
    Ok(())
}

pub(crate) fn settings(s: Settings) -> SkillSettings {
    SkillSettings {
        enabled: s.enabled,
        model: s.model,
    }
}

pub(crate) fn set_settings(
    app: &App,
    patch: &SkillSettingsPatch,
) -> Result<SkillSettings, ProtocolError> {
    let mut s = app.k.skill_settings();
    if let Some(file) = &app.opts.config {
        for (k, v) in [("enabled", patch.enabled), ("model", patch.model)] {
            if let Some(v) = v {
                skills::persist(file, "skills", k, &v.to_string())
                    .map_err(ProtocolError::Retryable)?;
            }
        }
    }
    s.enabled = patch.enabled.unwrap_or(s.enabled);
    s.model = patch.model.unwrap_or(s.model);
    app.k.set_skill_settings(s);
    Ok(settings(s))
}

async fn index(app: &App, dir: &str) -> Arc<Index> {
    let (k, d) = (app.k.clone(), dir.to_owned());
    tokio::task::spawn_blocking(move || k.skills(Path::new(&d)))
        .await
        .unwrap_or_default()
}
