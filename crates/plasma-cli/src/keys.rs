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
        return Err(format!("unknown key `{key}`; see `plasma config --help`"));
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

fn flat_host_alias(table: &str, key: &str) -> Option<(&'static str, &'static str)> {
    if table != "resources.host" {
        return None;
    }
    match key {
        "memory" => Some(("resources", "memory")),
        "cpu" => Some(("resources", "cpu")),
        "max_processes" => Some(("resources", "max_processes")),
        _ => None,
    }
}

fn lookup<'a>(doc: &'a toml::Table, table: &str, key: &str) -> Option<&'a toml::Value> {
    let mut cur = Some(doc);
    for part in table.split('.').filter(|p| !p.is_empty()) {
        cur = cur
            .and_then(|t| t.get(part))
            .and_then(toml::Value::as_table);
    }
    cur.and_then(|t| {
        t.get(key).or_else(|| {
            aliases_for(table, key)
                .iter()
                .find_map(|alias| t.get(*alias))
        })
    })
}

fn get_value<'a>(doc: &'a toml::Table, table: &str, key: &str) -> Option<&'a toml::Value> {
    lookup(doc, table, key)
        .or_else(|| flat_host_alias(table, key).and_then(|(ft, fk)| lookup(doc, ft, fk)))
}

fn apply_set(prev: &str, table: &str, key: &str, lit: &str) -> Result<String, String> {
    let next = plasma_kernel::config_edit::assign(prev, table, key, lit, aliases_for(table, key))?;
    if let Some((ft, fk)) = flat_host_alias(table, key) {
        plasma_kernel::config_edit::unset(&next, ft, fk, &[])
    } else {
        Ok(next)
    }
}

fn apply_unset(prev: &str, table: &str, key: &str) -> Result<String, String> {
    let next = plasma_kernel::config_edit::unset(prev, table, key, aliases_for(table, key))?;
    if let Some((ft, fk)) = flat_host_alias(table, key) {
        plasma_kernel::config_edit::unset(&next, ft, fk, &[])
    } else {
        Ok(next)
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
            match get_value(&doc, table, k) {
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
            let prefix = format!("{}: ", path.display());
            if path
                .try_exists()
                .map_err(|e| format!("{}: {e}", path.display()))?
            {
                plasma_kernel::config_edit::edit_file(&path, |prev| {
                    let next = apply_unset(&prev, table, k)?;
                    if next != prev {
                        crate::validate_global_config_str(&next).map_err(|e| {
                            let detail = e.strip_prefix(&prefix).unwrap_or(&e);
                            format!("invalid value (not saved): {detail}")
                        })?;
                    }
                    Ok(next)
                })?;
            }
            println!("unset {key}");
            Ok(0)
        }
        [c, key, val] if c == "set" => {
            let (table, k) = split(key)?;
            let lit = literal(key, val)?;
            let prefix = format!("{}: ", path.display());
            plasma_kernel::config_edit::edit_file(&path, |prev| {
                let next = apply_set(&prev, table, k, &lit)?;
                crate::validate_global_config_str(&next).map_err(|e| {
                    let detail = e.strip_prefix(&prefix).unwrap_or(&e);
                    format!("invalid value (not saved): {detail}")
                })?;
                Ok(next)
            })?;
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
    use super::{aliases_for, apply_set, apply_unset, get_value, literal, split};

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
    fn host_resources_handle_flat_resources_aliases_on_get_set_and_unset()
    -> Result<(), Box<dyn std::error::Error>> {
        let seed =
            "[resources]\nenabled = true\nmemory = \"60%\"\ncpu = \"70%\"\nmax_processes = 128\n";
        let doc: toml::Table = toml::from_str(seed)?;
        assert_eq!(
            get_value(&doc, "resources.host", "memory").and_then(toml::Value::as_str),
            Some("60%")
        );
        assert_eq!(
            get_value(&doc, "resources.host", "cpu").and_then(toml::Value::as_str),
            Some("70%")
        );
        assert_eq!(
            get_value(&doc, "resources.host", "max_processes").and_then(toml::Value::as_integer),
            Some(128)
        );

        let updated = apply_set(seed, "resources.host", "memory", "\"80%\"")?;
        let doc: toml::Table = toml::from_str(&updated)?;
        assert!(
            doc["resources"]
                .as_table()
                .and_then(|t| t.get("memory"))
                .is_none()
        );
        assert_eq!(
            get_value(&doc, "resources.host", "memory").and_then(toml::Value::as_str),
            Some("80%")
        );

        let cleared = apply_unset(&updated, "resources.host", "memory")?;
        let cleared = apply_unset(&cleared, "resources.host", "cpu")?;
        let cleared = apply_unset(&cleared, "resources.host", "max_processes")?;
        let doc: toml::Table = toml::from_str(&cleared)?;
        assert_eq!(get_value(&doc, "resources.host", "memory"), None);
        assert_eq!(get_value(&doc, "resources.host", "cpu"), None);
        assert_eq!(get_value(&doc, "resources.host", "max_processes"), None);
        assert_eq!(
            doc["resources"]
                .as_table()
                .and_then(|t| t.get("enabled"))
                .and_then(toml::Value::as_bool),
            Some(true)
        );
        Ok(())
    }

    #[test]
    fn unknown_key_points_to_config_help() {
        let err = split("not_a_real_key").unwrap_err();
        assert_eq!(
            err,
            "unknown key `not_a_real_key`; see `plasma config --help`"
        );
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
