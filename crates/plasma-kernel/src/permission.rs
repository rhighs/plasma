use std::path::Path;

use serde::Deserialize;

use crate::{Action, Rule, Rules, prompt};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub tool: String,
    pub pattern: String,
    pub action: String,
}

impl Entry {
    pub fn rule(&self, trusted: bool) -> Result<Option<Rule>, String> {
        let action = match self.action.as_str() {
            "allow" => Action::Allow,
            "ask" => Action::Ask,
            "deny" => Action::Deny,
            a => return Err(format!("unknown rule action `{a}`")),
        };
        if action == Action::Allow && !trusted {
            return Ok(None);
        }
        Rule::new(&self.tool, &self.pattern, action)
            .map(Some)
            .map_err(|e| e.to_string())
    }
}

#[derive(Deserialize)]
struct File {
    #[serde(default)]
    rule: Vec<Entry>,
}

pub(crate) fn project(cwd: &Path, rules: &mut Rules) -> Result<(), String> {
    let global = prompt::global();
    let trusted = prompt::trusted();
    for dir in prompt::layers(cwd) {
        if global.as_ref() == Some(&dir) {
            continue;
        }
        let file = dir.join("config.toml");
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        let cfg: File = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        let trusted = dir.parent().is_some_and(|p| trusted.iter().any(|t| t == p));
        for entry in cfg.rule {
            if let Some(rule) = entry
                .rule(trusted)
                .map_err(|e| format!("{}: {e}", file.display()))?
            {
                rules.push(rule);
            }
        }
    }
    Ok(())
}
