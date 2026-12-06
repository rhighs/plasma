use std::collections::BTreeSet;
use std::path::Path;

use agent_client_protocol_schema::v2::{
    AvailableCommand, AvailableCommandInput, Command, SessionConfigOption,
    SessionConfigOptionCategory, SessionConfigSelectGroup, SessionConfigSelectOption,
    SessionConfigSelectOptions, TextCommandInput,
};
use plasma_kernel::Kernel;

pub(crate) const CONFIG_MODEL: &str = "model";
pub(crate) const CONFIG_THOUGHT_LEVEL: &str = "thought_level";

pub(crate) fn config_options(
    kernel: &Kernel,
    active_model: Option<&str>,
) -> Vec<SessionConfigOption> {
    let mut out = Vec::new();
    let providers = kernel.providers();

    let (active_base, active_effort) = match active_model {
        Some(m) => match m.split_once('#') {
            Some((base, eff)) => (Some(base), Some(eff)),
            None => (Some(m), None),
        },
        None => (None, None),
    };

    let mut groups: Vec<SessionConfigSelectGroup> = Vec::new();
    let mut seen_values: BTreeSet<String> = BTreeSet::new();

    for provider in &providers {
        let mut opts: Vec<SessionConfigSelectOption> = Vec::new();
        for model_id in provider.model_ids() {
            let full = format!("{}/{}", provider.name, model_id);
            if seen_values.insert(full.clone()) {
                opts.push(SessionConfigSelectOption::new(full, model_id));
            }
        }
        if let Some(base) = active_base
            && let Some((pname, mid)) = base.split_once('/')
            && pname == provider.name
            && seen_values.insert(base.to_owned())
        {
            opts.insert(0, SessionConfigSelectOption::new(base, mid));
        }
        if !opts.is_empty() {
            groups.push(SessionConfigSelectGroup::new(
                provider.name.as_str(),
                &provider.name,
                opts,
            ));
        }
    }

    if let Some(base) = active_base
        && seen_values.insert(base.to_owned())
    {
        let label = base.rsplit('/').next().unwrap_or(base);
        let group_id = if groups.iter().any(|g| g.group_id.0.as_ref() == "custom") {
            "active"
        } else {
            "custom"
        };
        groups.insert(
            0,
            SessionConfigSelectGroup::new(
                group_id,
                "Custom",
                vec![SessionConfigSelectOption::new(base, label)],
            ),
        );
    }

    if let Some(current) = active_base
        && !groups.is_empty()
    {
        let option = SessionConfigOption::select(
            CONFIG_MODEL,
            "Model",
            current,
            SessionConfigSelectOptions::Grouped(groups),
        )
        .category(SessionConfigOptionCategory::Model)
        .description("Inference provider and model (`<provider>/<model>`)");
        out.push(option);
    }

    if let Some(base) = active_base
        && let Some((pname, mid)) = base.split_once('/')
        && let Some(provider) = providers.iter().find(|p| p.name == pname)
    {
        let levels = provider.levels(mid);
        if !levels.efforts.is_empty() {
            let mut choices: Vec<SessionConfigSelectOption> = levels
                .efforts
                .iter()
                .map(|e| SessionConfigSelectOption::new(e.as_str(), e.as_str()))
                .collect();
            let current = active_effort
                .filter(|eff| levels.efforts.iter().any(|e| e.as_str() == *eff))
                .or_else(|| levels.default.as_ref().map(|e| e.as_str()))
                .or_else(|| levels.efforts.first().map(|e| e.as_str()));
            if let Some(current) = current {
                if !choices.iter().any(|c| c.value.0.as_ref() == current) {
                    choices.insert(0, SessionConfigSelectOption::new(current, current));
                }
                let option = SessionConfigOption::select(
                    CONFIG_THOUGHT_LEVEL,
                    "Reasoning Effort",
                    current,
                    SessionConfigSelectOptions::Ungrouped(choices),
                )
                .category(SessionConfigOptionCategory::ThoughtLevel)
                .description("Reasoning effort level for the active model");
                out.push(option);
            }
        }
    }

    out
}

pub(crate) fn available_commands(kernel: &Kernel, cwd: &Path) -> Vec<AvailableCommand> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut cmds: Vec<AvailableCommand> = Vec::new();

    seen.insert("compact".to_owned());
    cmds.push(AvailableCommand::Command(Command::new(
        "compact",
        "Summarize session history to free context window space",
    )));

    let index = kernel.skills(cwd);
    for skill in &index.skills {
        if !skill.user {
            continue;
        }
        if skill.name.is_empty()
            || skill.name.chars().any(char::is_whitespace)
            || !seen.insert(skill.name.clone())
        {
            continue;
        }
        let desc = if skill.description.trim().is_empty() {
            format!("Run skill `{}`", skill.name)
        } else {
            skill.description.trim().to_owned()
        };
        let mut cmd = Command::new(&skill.name, desc);
        if let Some(hint) = skill.args.as_deref().filter(|h| !h.trim().is_empty()) {
            cmd = cmd.input(AvailableCommandInput::Text(TextCommandInput::new(
                hint.trim(),
            )));
        }
        cmds.push(AvailableCommand::Command(cmd));
    }

    cmds
}

pub(crate) fn context_window(kernel: &Kernel, model: Option<&str>) -> u64 {
    const FALLBACK_WINDOW: u64 = 200_000;
    let Some(model) = model else {
        return FALLBACK_WINDOW;
    };
    let base = model.split('#').next().unwrap_or(model);
    let Some((pname, mid)) = base.split_once('/') else {
        return FALLBACK_WINDOW;
    };
    kernel
        .providers()
        .into_iter()
        .find(|p| p.name == pname)
        .and_then(|p| p.spec(mid).context)
        .map(u64::from)
        .unwrap_or(FALLBACK_WINDOW)
}

#[cfg(test)]
mod tests {
    use agent_client_protocol_schema::v2::SessionConfigKind;
    use plasma_provider::{Auth, Provider, Reasoning, Wire};
    use serde_json::json;

    use super::*;

    #[tokio::test]
    async fn config_options_lists_discovered_cached_models_for_preset_provider()
    -> Result<(), Box<dyn std::error::Error>> {
        let tmp = tempfile::tempdir()?;
        let data = tmp.path().join("data");
        let discovery = data.join("discovery");
        std::fs::create_dir_all(&discovery)?;

        let provider = Provider {
            name: "acp-preset-test".into(),
            wire: Wire::OpenaiChat,
            base_url: "http://acp-preset-test.invalid/v1".into(),
            auth: Auth::None,
            headers: Vec::new(),
            reasoning: Reasoning::default(),
            models: Vec::new(),
        };
        std::fs::write(
            discovery.join("acp-preset-test.json"),
            serde_json::to_vec(&json!({
                "base_url": provider.base_url,
                "fetched": 0,
                "models": {
                    "discovered-a": {
                        "efforts": ["low", "high"],
                        "default": "high",
                        "mandatory": false,
                        "source": "api"
                    }
                },
                "limits": {
                    "discovered-b": [128_000, 4_096]
                }
            }))?,
        )?;

        let mut cfg = plasma_kernel::Config::new(vec![provider.clone()], data.join("creds"));
        cfg.discover = false;
        let kernel = Kernel::open(&data, cfg)?;

        let options = config_options(&kernel, Some("acp-preset-test/discovered-a"));
        let model_opt = options
            .iter()
            .find(|o| o.config_id.0.as_ref() == CONFIG_MODEL)
            .ok_or("missing model config option")?;
        let SessionConfigKind::Select(select) = &model_opt.kind else {
            panic!("expected select config option");
        };
        let SessionConfigSelectOptions::Grouped(groups) = &select.options else {
            panic!("expected grouped model options");
        };
        let group = groups
            .iter()
            .find(|g| g.group_id.0.as_ref() == "acp-preset-test")
            .ok_or("missing preset provider group")?;
        let values: Vec<&str> = group.options.iter().map(|o| o.value.0.as_ref()).collect();
        assert_eq!(
            values,
            vec![
                "acp-preset-test/discovered-a",
                "acp-preset-test/discovered-b",
            ]
        );

        plasma_provider::forget(&discovery, &provider);
        kernel.shutdown().await;
        Ok(())
    }
}
