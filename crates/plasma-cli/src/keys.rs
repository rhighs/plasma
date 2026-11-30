//! `plasma config get|set|path`: one scalar setting of `~/.plasma/config.toml`,
//! written in place and checked by the startup parser before it stays.

use std::path::PathBuf;

use crate::paint::Paint;

pub const USAGE: &str = "usage: plasma config get <key> | set <key> <value> | path";

const KEYS: [&str; 9] = [
    "model",
    "image_model",
    "effort",
    "yolo",
    "web.allow_private",
    "web.search.provider",
    "web.search.key_env",
    "web.search.url",
    "update.channel",
];

fn file() -> Result<PathBuf, String> {
    Ok(plasma_kernel::prompt::global()
        .ok_or("set HOME")?
        .join("config.toml"))
}

fn split(key: &str) -> Result<(&str, &str), String> {
    if !KEYS.contains(&key) {
        return Err(format!("unknown key `{key}`\n{USAGE}"));
    }
    Ok(key.rsplit_once('.').map_or(("", key), |(t, k)| (t, k)))
}

fn escape_toml_string(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 2);
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\u{0008}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{000C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            c if (c as u32) < 0x20 || c == '\u{007F}' => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn literal(key: &str, val: &str) -> Result<String, String> {
    match key {
        "yolo" | "web.allow_private" => match val {
            "true" | "false" => Ok(val.to_owned()),
            _ => Err(format!("{key} is true or false")),
        },
        "update.channel" => match val {
            "stable" | "dev" => Ok(format!("\"{val}\"")),
            _ => Err(format!("{key} is stable or dev")),
        },
        _ if val.is_empty() => Err(format!("{key} needs a value")),
        _ => Ok(escape_toml_string(val)),
    }
}

fn header(l: &str) -> Option<&str> {
    let t = l.split('#').next().unwrap_or(l).trim();
    if t.starts_with("[[") {
        return None;
    }
    Some(t.strip_prefix('[')?.strip_suffix(']')?.trim())
}

fn assign(text: &str, table: &str, key: &str, lit: &str) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let start = if table.is_empty() {
        Some(0)
    } else {
        lines
            .iter()
            .position(|l| header(l) == Some(table))
            .map(|i| i + 1)
    };
    let Some(a) = start else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{table}]"));
        lines.push(format!("{key} = {lit}"));
        return lines.join("\n") + "\n";
    };
    let b = (a..lines.len())
        .find(|&i| lines[i].trim_start().starts_with('['))
        .unwrap_or(lines.len());
    let line = format!("{key} = {lit}");
    let matches_key = |t: &str, name: &str| {
        t.strip_prefix(name)
            .is_some_and(|r| r.trim_start().starts_with('='))
    };
    let hit = (a..b).find(|&i| {
        let t = lines[i].trim_start();
        matches_key(t, key) || (table.is_empty() && key == "effort" && matches_key(t, "reasoning"))
    });
    match hit {
        Some(i) => lines[i] = line,
        None => {
            let at = (a..b)
                .rev()
                .find(|&i| !lines[i].trim().is_empty())
                .map_or(a, |i| i + 1);
            lines.insert(at, line);
        }
    }
    lines.join("\n") + "\n"
}

fn read_opt(path: &PathBuf) -> Result<Option<String>, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(Some(t)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

fn read(path: &PathBuf) -> Result<String, String> {
    Ok(read_opt(path)?.unwrap_or_default())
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
                Some(_) => println!("(not a scalar)"),
                None => println!("(unset)"),
            }
            Ok(0)
        }
        [c, key, val] if c == "set" => {
            let (table, k) = split(key)?;
            let prev = read_opt(&path)?;
            let had = prev.is_some();
            let old = prev.unwrap_or_default();
            let new = assign(&old, table, k, &literal(key, val)?);
            toml::from_str::<toml::Table>(&new).map_err(|e| format!("{}: {e}", path.display()))?;
            plasma_kernel::mcpcfg::save(&path, &new)?;
            if let Err(e) = crate::load() {
                if had {
                    plasma_kernel::mcpcfg::save(&path, &old)?;
                } else {
                    match std::fs::remove_file(&path) {
                        Ok(()) => {}
                        Err(re) if re.kind() == std::io::ErrorKind::NotFound => {}
                        Err(re) => return Err(format!("{}: {re}", path.display())),
                    }
                }
                return Err(format!("not set, the startup parser refused it: {e}"));
            }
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
    use super::{assign, header, literal};

    #[test]
    fn assign_replaces_inserts_and_keeps_the_rest() {
        let t =
            "# hi\nmodel = \"a\" # c\n\n[web]\nallow_private = false\n\n[[rule]]\ntool = \"b\"\n";
        let t = assign(t, "", "model", "\"b\"");
        assert!(t.starts_with("# hi\nmodel = \"b\"\n\n[web]"), "{t}");
        let t = assign(&t, "", "yolo", "true");
        assert!(
            t.starts_with("# hi\nmodel = \"b\"\nyolo = true\n\n[web]"),
            "{t}"
        );
        let t = assign(&t, "web", "allow_private", "true");
        assert!(t.contains("[web]\nallow_private = true\n\n[[rule]]"), "{t}");
        let t = assign(&t, "web.search", "provider", "\"exa\"");
        assert!(
            t.ends_with("tool = \"b\"\n\n[web.search]\nprovider = \"exa\"\n"),
            "{t}"
        );
    }

    #[test]
    fn setting_effort_replaces_existing_reasoning_alias() -> Result<(), toml::de::Error> {
        let t = "model = \"a/b\"\nreasoning = \"high\" # legacy\n";
        let out = assign(t, "", "effort", "\"low\"");
        assert!(!out.contains("reasoning"), "{out}");
        assert!(out.contains("effort = \"low\""), "{out}");
        let parsed: crate::FileCfg = toml::from_str(&out)?;
        assert!(parsed.effort.is_some());
        Ok(())
    }

    #[test]
    fn header_recognizes_tables_with_inline_comments() -> Result<(), toml::de::Error> {
        assert_eq!(header("[web] # comment"), Some("web"));
        assert_eq!(header("  [ web.search ] # [ignored]"), Some("web.search"));
        assert_eq!(header("[[rule]] # comment"), None);
        assert_eq!(header("# [web]"), None);
        assert_eq!(header("[web] trailing"), None);

        let t = "[web] # comment\nallow_private = false\n";
        let out = assign(t, "web", "allow_private", "true");
        assert_eq!(out.matches("[web]").count(), 1, "{out}");
        assert_eq!(out, "[web] # comment\nallow_private = true\n");
        let _: toml::Table = toml::from_str(&out)?;
        Ok(())
    }

    #[test]
    fn literal_escapes_control_characters_for_toml() -> Result<(), Box<dyn std::error::Error>> {
        let raw = "a\nb\rc\td\\e\"f\u{0008}\u{000C}\u{0000}\u{001B}\u{007F}g";
        let lit = literal("model", raw)?;
        assert!(!lit.contains('\n') && !lit.contains('\r') && !lit.contains('\t'));
        assert!(lit.contains("\\n"), "{lit}");
        assert!(lit.contains("\\r"), "{lit}");
        assert!(lit.contains("\\t"), "{lit}");
        assert!(lit.contains("\\b"), "{lit}");
        assert!(lit.contains("\\f"), "{lit}");
        assert!(lit.contains("\\u0000"), "{lit}");
        assert!(lit.contains("\\u001B"), "{lit}");
        assert!(lit.contains("\\u007F"), "{lit}");
        let doc: toml::Table = toml::from_str(&format!("model = {lit}\n"))?;
        assert_eq!(doc.get("model").and_then(toml::Value::as_str), Some(raw));
        Ok(())
    }
}
