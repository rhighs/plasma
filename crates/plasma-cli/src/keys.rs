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
        _ => Ok(format!(
            "\"{}\"",
            val.replace('\\', "\\\\").replace('"', "\\\"")
        )),
    }
}

fn header(l: &str) -> Option<&str> {
    let t = l.trim();
    (t.starts_with('[') && !t.starts_with("[["))
        .then(|| t.trim_start_matches('[').trim_end_matches(']').trim())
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
        let mut out = lines.join("\n");
        out.push('\n');
        return out;
    };
    let b = (a..lines.len())
        .find(|&i| lines[i].trim_start().starts_with('['))
        .unwrap_or(lines.len());
    let line = format!("{key} = {lit}");
    let hit = (a..b).find(|&i| {
        let t = lines[i].trim_start();
        t.strip_prefix(key)
            .is_some_and(|r| r.trim_start().starts_with('='))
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
    let mut out = lines.join("\n");
    out.push('\n');
    out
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
                Some(_) => println!("(not a scalar)"),
                None => println!("(unset)"),
            }
            Ok(0)
        }
        [c, key, val] if c == "set" => {
            let (table, k) = split(key)?;
            let old = read(&path)?;
            let new = assign(&old, table, k, &literal(key, val)?);
            toml::from_str::<toml::Table>(&new).map_err(|e| format!("{}: {e}", path.display()))?;
            plasma_kernel::mcpcfg::save(&path, &new)?;
            if let Err(e) = crate::load() {
                plasma_kernel::mcpcfg::save(&path, &old)?;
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
    use super::assign;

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
}
