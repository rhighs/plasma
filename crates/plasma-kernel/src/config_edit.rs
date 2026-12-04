use std::fmt::Write as _;
use std::path::Path;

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

pub fn header(line: &str) -> Option<&str> {
    let t = line.split('#').next().unwrap_or(line).trim();
    if t.starts_with("[[") {
        return None;
    }
    Some(t.strip_prefix('[')?.strip_suffix(']')?.trim())
}

pub fn assign(
    text: &str,
    table: &str,
    key: &str,
    lit: &str,
    aliases: &[&str],
) -> Result<String, String> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| e.to_string())?;
    let mut value = lit.parse::<toml_edit::Value>().map_err(|e| e.to_string())?;
    let mut item = doc.as_item_mut();
    for part in table.split('.').filter(|p| !p.is_empty()) {
        let inline = item.is_inline_table();
        item = item
            .as_table_like_mut()
            .ok_or_else(|| format!("{table} is not a table"))?
            .entry(part)
            .or_insert_with(|| {
                if inline {
                    toml_edit::value(toml_edit::InlineTable::new())
                } else {
                    let mut t = toml_edit::Table::new();
                    t.set_implicit(true);
                    toml_edit::Item::Table(t)
                }
            });
    }
    let target = item
        .as_table_like_mut()
        .ok_or_else(|| format!("{table} is not a table"))?;
    for alias in aliases {
        target.remove(alias);
    }
    let slot = target.entry(key).or_insert(toml_edit::Item::None);
    if let Some(old) = slot.as_value() {
        *value.decor_mut() = old.decor().clone();
    }
    *slot = toml_edit::Item::Value(value);
    let out = doc.to_string();
    let parsed: toml::Table = toml::from_str(&out).map_err(|e| e.to_string())?;
    let want: toml::Table = toml::from_str(&format!("v = {lit}")).map_err(|e| e.to_string())?;
    let target = table
        .split('.')
        .filter(|p| !p.is_empty())
        .try_fold(&parsed, |t, p| t.get(p)?.as_table());
    if target.and_then(|t| t.get(key)) != want.get("v") {
        return Err(format!("could not set {key}"));
    }
    Ok(out)
}

pub fn unset(text: &str, table: &str, key: &str, aliases: &[&str]) -> Result<String, String> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| e.to_string())?;
    let mut item = doc.as_item_mut();
    for part in table.split('.').filter(|p| !p.is_empty()) {
        let Some(next) = item.get_mut(part) else {
            return Ok(text.to_owned());
        };
        item = next;
    }
    let target = item
        .as_table_like_mut()
        .ok_or_else(|| format!("{table} is not a table"))?;
    target.remove(key);
    for alias in aliases {
        target.remove(alias);
    }
    Ok(doc.to_string())
}

pub fn edit_file(
    file: &Path,
    edit: impl FnOnce(String) -> Result<String, String>,
) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let out = edit(text).map_err(|e| format!("{}: {e}", file.display()))?;
    crate::mcpcfg::save(file, &out)
}

pub fn persist(file: &Path, table: &str, key: &str, lit: &str) -> Result<(), String> {
    persist_with_aliases(file, table, key, lit, &[])
}

pub fn persist_with_aliases(
    file: &Path,
    table: &str,
    key: &str,
    lit: &str,
    aliases: &[&str],
) -> Result<(), String> {
    edit_file(file, |text| assign(&text, table, key, lit, aliases))
}

#[cfg(test)]
mod tests {
    use super::{assign, escape_toml_string, header, persist, persist_with_aliases};

    #[test]
    fn assign_replaces_inserts_and_keeps_the_rest() -> Result<(), String> {
        let t =
            "# hi\nmodel = \"a\" # c\n\n[web]\nallow_private = false\n\n[[rule]]\ntool = \"b\"\n";
        let t = assign(t, "", "model", "\"b\"", &[])?;
        assert!(t.starts_with("# hi\nmodel = \"b\" # c\n\n[web]"), "{t}");
        let t = assign(&t, "", "yolo", "true", &[])?;
        assert!(
            t.starts_with("# hi\nmodel = \"b\" # c\nyolo = true\n\n[web]"),
            "{t}"
        );
        let t = assign(&t, "web", "allow_private", "true", &[])?;
        assert!(t.contains("[web]\nallow_private = true\n\n[[rule]]"), "{t}");
        let t = assign(&t, "web.search", "provider", "\"exa\"", &[])?;
        assert!(
            t.contains("[web.search]\nprovider = \"exa\"\n")
                && t.contains("[[rule]]\ntool = \"b\"\n"),
            "{t}"
        );
        Ok(())
    }

    #[test]
    fn header_recognizes_tables_with_inline_comments() -> Result<(), Box<dyn std::error::Error>> {
        assert_eq!(header("[web] # comment"), Some("web"));
        assert_eq!(header("  [ web.search ] # [ignored]"), Some("web.search"));
        assert_eq!(header("[[rule]] # comment"), None);
        assert_eq!(header("# [web]"), None);
        assert_eq!(header("[web] trailing"), None);

        let t = "[web] # comment\nallow_private = false\n";
        let out = assign(t, "web", "allow_private", "true", &[])?;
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
        persist(&file, "skills", "model", "false")?;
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
