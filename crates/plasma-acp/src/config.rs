//! Builds ACP v2 `SessionConfigOption` and `AvailableCommand` lists from Plasma's Kernel.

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

/// Builds the full list of ACP v2 session configuration options for `active_model`
/// (in `<provider>/<model>` or `<provider>/<model>#<effort>` form).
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

    // Build provider-grouped model options. Every configured provider's known models
    // are listed; if the active model isn't in the static catalog (e.g. custom/discovered
    // model), ensure it is included so `currentValue` always belongs to `options`.
    let mut groups: Vec<SessionConfigSelectGroup> = Vec::new();
    let mut seen_values: BTreeSet<String> = BTreeSet::new();

    for provider in &providers {
        let mut opts: Vec<SessionConfigSelectOption> = Vec::new();
        for model in &provider.models {
            let full = format!("{}/{}", provider.name, model.id);
            if seen_values.insert(full.clone()) {
                opts.push(SessionConfigSelectOption::new(full, &model.id));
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
        groups.insert(
            0,
            SessionConfigSelectGroup::new(
                "custom",
                "Custom",
                vec![SessionConfigSelectOption::new(base, label)],
            ),
        );
    }

    if let Some(current) = active_base
        .map(str::to_owned)
        .or_else(|| {
            groups
                .first()
                .and_then(|g| g.options.first())
                .map(|o| o.value.to_string())
        })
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

    // Reasoning / thought-level selector for the active model when it exposes effort levels.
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

/// Builds the list of slash commands available in `cwd`: built-ins plus
/// user-invocable Plasma skills.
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
        // ACP v2 command names MUST NOT contain whitespace and MUST be unique.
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

/// Looks up the context window (in tokens) for `<provider>/<model>` (ignoring `#effort`).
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
