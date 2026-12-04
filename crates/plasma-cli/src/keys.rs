use std::path::PathBuf;

use crate::paint::Paint;

pub const USAGE: &str = "usage: plasma config get <key> | set <key> <value> | unset <key> | path";

const KEYS: [&str; 18] = [
    "model",
    "image_model",
    "sandbox.image",
    "effort",
    "web.allow_private",
    "web.search.provider",
    "web.search.key_env",
    "web.search.url",
    "update.channel",
    "resources.enabled",
    "resources.host.memory",
    "resources.host.cpu",
    "resources.host.max_processes",
    "resources.sandbox.memory",
    "resources.sandbox.cpu",
    "resources.sandbox.max_processes",
    "resources.command.memory",
    "resources.command.cpu",
];

fn file() -> Result<PathBuf, String> {
    Ok(crate::Paths::get()?.file())
}

fn split(key: &str) -> Result<(&str, &str), String> {
    if !KEYS.contains(&key) {
        return Err(format!("unknown key `{key}`\n{USAGE}"));
    }
    Ok(key.rsplit_once('.').map_or(("", key), |(t, k)| (t, k)))
}

fn literal(key: &str, val: &str) -> Result<String, String> {
    match key {
        "web.allow_private" | "resources.enabled" => match val {
            "true" | "false" => Ok(val.to_owned()),
            _ => Err(format!("{key} is true or false")),
        },
        "resources.host.memory" | "resources.sandbox.memory" | "resources.command.memory" => val
            .parse::<plasma_kernel::MemBudget>()
            .map(plasma_kernel::MemBudget::toml_literal)
            .map_err(|e| format!("{key}: {e}")),
        "resources.host.cpu" | "resources.sandbox.cpu" | "resources.command.cpu" => val
            .parse::<plasma_kernel::CpuBudget>()
            .map(plasma_kernel::CpuBudget::toml_literal)
            .map_err(|e| format!("{key}: {e}")),
        "resources.host.max_processes" | "resources.sandbox.max_processes" => val
            .parse::<u32>()
            .ok()
            .filter(|&n| n >= 1)
            .map(|n| n.to_string())
            .ok_or_else(|| format!("{key} must be an integer >= 1")),
        "sandbox.image" if !plasma_tools::docker::valid_image_ref(val) => {
            Err("sandbox.image needs a Docker image reference".into())
        }
        "update.channel" => match val {
            "stable" | "dev" => Ok(format!("\"{val}\"")),
            _ => Err(format!("{key} is stable or dev")),
        },
        _ if val.is_empty() => Err(format!("{key} needs a value")),
        _ => Ok(plasma_kernel::config_edit::escape_toml_string(val)),
    }
}

fn aliases_for(table: &str, key: &str) -> &'static [&'static str] {
    if table.is_empty() && key == "effort" {
        &["reasoning"]
    } else {
        &[]
    }
}

fn read(path: &PathBuf) -> Result<String, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

pub fn run(args: &[String]) -> Result<u8, String> {
    let path = file()?;
    match args {
        [c] if c == "path" => {
            println!("{}", path.display());
            Ok(0)
        }
        [c, key] if c == "get" => {
            let (table, k) = split(key)?;
            let doc: toml::Table =
                toml::from_str(&read(&path)?).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut cur = Some(&doc);
            for part in table.split('.').filter(|p| !p.is_empty()) {
                cur = cur
                    .and_then(|t| t.get(part))
                    .and_then(toml::Value::as_table);
            }
            let val = cur.and_then(|t| {
                t.get(k)
                    .or_else(|| (k == "effort").then(|| t.get("reasoning")).flatten())
            });
            match val {
                Some(toml::Value::String(v)) => println!("{v}"),
                Some(toml::Value::Boolean(v)) => println!("{v}"),
                Some(toml::Value::Integer(v)) => println!("{v}"),
                Some(toml::Value::Float(v)) => println!("{v}"),
                Some(_) => println!("(not a scalar)"),
                None => println!("(unset)"),
            }
            Ok(0)
        }
        [c, key] if c == "unset" => {
            let (table, k) = split(key)?;
            let prev = read(&path)?;
            let next = plasma_kernel::config_edit::unset(&prev, table, k, aliases_for(table, k))?;
            if next != prev {
                crate::validate_global_config_str(&next)?;
                plasma_kernel::mcpcfg::save(&path, &next)?;
            }
            println!("unset {key}");
            Ok(0)
        }
        [c, key, val] if c == "set" => {
            let (table, k) = split(key)?;
            let prev = read(&path)?;
            let lit = literal(key, val)?;
            let next =
                plasma_kernel::config_edit::assign(&prev, table, k, &lit, aliases_for(table, k))
                    .map_err(|e| format!("{}: {e}", path.display()))?;
            crate::validate_global_config_str(&next)
                .map_err(|e| format!("not set, the startup parser refused it: {e}"))?;
            plasma_kernel::mcpcfg::save(&path, &next)?;
            println!(
                "{}",
                Paint::stdout().green(&format!("set {key} in {}", path.display()))
            );
            Ok(0)
        }
        _ => Err(USAGE.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::{aliases_for, literal};

    #[test]
    fn setting_effort_replaces_existing_reasoning_alias_for_file_cfg()
    -> Result<(), Box<dyn std::error::Error>> {
        let t = "model = \"a/b\"\nreasoning = \"high\" # legacy\n";
        let out = plasma_kernel::config_edit::assign(
            t,
            "",
            "effort",
            "\"low\"",
            aliases_for("", "effort"),
        )?;
        assert!(!out.contains("reasoning"), "{out}");
        assert!(out.contains("effort = \"low\""), "{out}");
        let parsed: crate::FileCfg = toml::from_str(&out)?;
        assert!(parsed.effort.is_some());
        Ok(())
    }

    #[test]
    fn literal_validates_booleans_channels_and_escapes_strings()
    -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(literal("web.allow_private", "true")?, "true");
        assert!(literal("web.allow_private", "yes").is_err());
        assert_eq!(literal("update.channel", "dev")?, "\"dev\"");
        assert!(literal("update.channel", "nightly").is_err());
        assert!(literal("model", "").is_err());

        let raw = "a\nb\rc\td\\e\"f\u{0008}\u{000C}\u{0000}\u{001B}\u{007F}g";
        let lit = literal("model", raw)?;
        let doc: toml::Table = toml::from_str(&format!("model = {lit}\n"))?;
        assert_eq!(doc.get("model").and_then(toml::Value::as_str), Some(raw));
        Ok(())
    }
}
