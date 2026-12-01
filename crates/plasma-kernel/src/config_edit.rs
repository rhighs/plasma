//! Surgical in-place edits of scalar keys in `config.toml`, keeping comments
//! and formatting intact and validating the resulting TOML before atomic save.

use std::fmt::Write as _;
use std::path::Path;

/// Escapes `val` as a TOML basic string (`"..."`), encoding backslashes,
/// quotes, and control characters.
pub fn escape_toml_string(val: &str) -> String {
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
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Parses a `[table]` header line, ignoring trailing `#` comments and
/// excluding `[[array]]` headers.
pub fn header(line: &str) -> Option<&str> {
    let t = line.split('#').next().unwrap_or(line).trim();
    if t.starts_with("[[") {
        return None;
    }
    Some(t.strip_prefix('[')?.strip_suffix(']')?.trim())
}

/// Returns `text` with `key = lit` (a TOML literal) replaced or inserted in
/// `[table]` (or top-level when `table` is empty). Any existing line matching
/// one of `aliases` in the same section is replaced in place with `key`.
pub fn assign(text: &str, table: &str, key: &str, lit: &str, aliases: &[&str]) -> String {
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let start = if table.is_empty() {
        Some(0)
    } else {
        lines
            .iter()
            .position(|l| header(l) == Some(table))
            .map(|i| i + 1)
    };
    let line = format!("{key} = {lit}");
    let Some(a) = start else {
        if lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.push(format!("[{table}]"));
        lines.push(line);
        let mut out = lines.join("\n");
        out.push('\n');
        return out;
    };
    let b = (a..lines.len())
        .find(|&i| lines[i].trim_start().starts_with('['))
        .unwrap_or(lines.len());
    let matches_key = |t: &str, name: &str| {
        t.strip_prefix(name)
            .is_some_and(|r| r.trim_start().starts_with('='))
    };
    let hit = (a..b).find(|&i| {
        let t = lines[i].trim_start();
        matches_key(t, key) || aliases.iter().any(|alias| matches_key(t, alias))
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

fn validate(file: &Path, text: &str, table: &str, key: &str, lit: &str) -> Result<(), String> {
    let parsed: toml::Table =
        toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
    let want = toml::from_str::<toml::Table>(&format!("v = {lit}"))
        .ok()
        .and_then(|mut t| t.remove("v"));
    let mut cur = Some(&parsed);
    for part in table.split('.').filter(|p| !p.is_empty()) {
        cur = cur
            .and_then(|t| t.get(part))
            .and_then(toml::Value::as_table);
    }
    let actual = cur.and_then(|t| t.get(key));
    if actual != want.as_ref() {
        let target = if table.is_empty() {
            key.to_owned()
        } else {
            format!("[{table}]")
        };
        return Err(format!("{}: edit {target} by hand", file.display()));
    }
    Ok(())
}

/// Sets `key = lit` (a TOML literal) in `[table]` (or top-level when `table` is
/// empty) of `file`, keeping every other byte as written, validating the result
/// with `toml::from_str`, and saving atomically.
pub fn persist(file: &Path, table: &str, key: &str, lit: &str) -> Result<(), String> {
    persist_with_aliases(file, table, key, lit, &[])
}

/// Like [`persist`], also replacing any existing key named in `aliases` within
/// the same section.
pub fn persist_with_aliases(
    file: &Path,
    table: &str,
    key: &str,
    lit: &str,
    aliases: &[&str],
) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let out = assign(&text, table, key, lit, aliases);
    validate(file, &out, table, key, lit)?;
    crate::mcpcfg::save(file, &out)
}

#[cfg(test)]
mod tests {
    use super::{assign, escape_toml_string, header, persist, persist_with_aliases};

    #[test]
    fn assign_replaces_inserts_and_keeps_the_rest() {
        let t =
            "# hi\nmodel = \"a\" # c\n\n[web]\nallow_private = false\n\n[[rule]]\ntool = \"b\"\n";
        let t = assign(t, "", "model", "\"b\"", &[]);
        assert!(t.starts_with("# hi\nmodel = \"b\"\n\n[web]"), "{t}");
        let t = assign(&t, "", "yolo", "true", &[]);
        assert!(
            t.starts_with("# hi\nmodel = \"b\"\nyolo = true\n\n[web]"),
            "{t}"
        );
        let t = assign(&t, "web", "allow_private", "true", &[]);
        assert!(t.contains("[web]\nallow_private = true\n\n[[rule]]"), "{t}");
        let t = assign(&t, "web.search", "provider", "\"exa\"", &[]);
        assert!(
            t.ends_with("tool = \"b\"\n\n[web.search]\nprovider = \"exa\"\n"),
            "{t}"
        );
    }

    #[test]
    fn header_recognizes_tables_with_inline_comments() -> Result<(), toml::de::Error> {
        assert_eq!(header("[web] # comment"), Some("web"));
        assert_eq!(header("  [ web.search ] # [ignored]"), Some("web.search"));
        assert_eq!(header("[[rule]] # comment"), None);
        assert_eq!(header("# [web]"), None);
        assert_eq!(header("[web] trailing"), None);

        let t = "[web] # comment\nallow_private = false\n";
        let out = assign(t, "web", "allow_private", "true", &[]);
        assert_eq!(out.matches("[web]").count(), 1, "{out}");
        assert_eq!(out, "[web] # comment\nallow_private = true\n");
        let _: toml::Table = toml::from_str(&out)?;
        Ok(())
    }

    #[test]
    fn escape_toml_string_encodes_control_characters() -> Result<(), Box<dyn std::error::Error>> {
        let raw = "a\nb\rc\td\\e\"f\u{0008}\u{000C}\u{0000}\u{001B}\u{007F}g";
        let lit = escape_toml_string(raw);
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

    #[test]
    fn persist_edits_table_top_level_and_nested_tables_atomically() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let file = dir.path().join("config.toml");
        let seed =
            "# mine\nmodel = \"a/b\"  # keep\n\n[skills]\n# note\nmodel = false\n\n[tui]\nx = 1\n";
        std::fs::write(&file, seed).map_err(|e| e.to_string())?;
        persist(&file, "skills", "model", "true")?;
        persist(&file, "skills", "enabled", "false")?;
        let got = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        assert_eq!(
            got,
            "# mine\nmodel = \"a/b\"  # keep\n\n[skills]\n# note\nmodel = true\nenabled = false\n\n[tui]\nx = 1\n"
        );

        persist(&file, "web.search", "provider", "\"exa\"")?;
        persist(&file, "web.search", "provider", "\"brave\"")?;
        let got = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        assert!(
            got.ends_with("[web.search]\nprovider = \"brave\"\n"),
            "{got}"
        );

        persist(&file, "", "yolo", "true")?;
        let got = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        assert!(
            got.starts_with("# mine\nmodel = \"a/b\"  # keep\nyolo = true\n\n[skills]\n"),
            "{got}"
        );

        let fresh = dir.path().join("new.toml");
        persist(&fresh, "skills", "model", "true")?;
        assert_eq!(
            std::fs::read_to_string(&fresh).map_err(|e| e.to_string())?,
            "[skills]\nmodel = true\n"
        );

        let fresh_top = dir.path().join("top.toml");
        persist(&fresh_top, "", "yolo", "false")?;
        assert_eq!(
            std::fs::read_to_string(&fresh_top).map_err(|e| e.to_string())?,
            "yolo = false\n"
        );

        std::fs::write(&file, "skills = { model = true }\n").map_err(|e| e.to_string())?;
        assert!(persist(&file, "skills", "model", "false").is_err());
        Ok(())
    }

    #[test]
    fn persist_with_aliases_replaces_legacy_alias_in_place() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "model = \"a/b\"\nreasoning = \"high\" # legacy\n")
            .map_err(|e| e.to_string())?;
        persist_with_aliases(&file, "", "effort", "\"low\"", &["reasoning"])?;
        let out = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        assert!(!out.contains("reasoning"), "{out}");
        assert_eq!(out, "model = \"a/b\"\neffort = \"low\"\n");
        Ok(())
    }

    #[test]
    fn persist_writes_string_value_into_table_with_commented_header() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "[compaction] # keep\nat = \"80%\"\n").map_err(|e| e.to_string())?;
        persist(&file, "compaction", "at", "\"90%\"")?;
        assert_eq!(
            std::fs::read_to_string(&file).map_err(|e| e.to_string())?,
            "[compaction] # keep\nat = \"90%\"\n"
        );
        Ok(())
    }
}
