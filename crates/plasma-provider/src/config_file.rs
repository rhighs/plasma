//! Format-preserving, atomic editing of `[providers.<name>]` tables in user
//! `config.toml`.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Deserialize;

use crate::error::Error;
use crate::provider::{AuthSpec, Model, Patch, Patches, Price};
use crate::types::Style;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Default, Deserialize)]
struct ProvidersDoc {
    #[serde(default)]
    providers: Patches,
}

/// Reads the `[providers]` tables from `file`. Returns an empty map when the
/// file does not exist.
pub fn read_patches(file: &Path) -> Result<Patches, Error> {
    let text = read_or_empty(file)?;
    parse_patches(&text, file)
}

fn parse_patches(text: &str, file: &Path) -> Result<Patches, Error> {
    let doc: ProvidersDoc = toml::from_str(text).map_err(|e| Error::Config {
        path: file.to_owned(),
        msg: e.to_string(),
    })?;
    Ok(doc.providers)
}

fn read_or_empty(file: &Path) -> Result<String, Error> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(Error::Config {
            path: file.to_owned(),
            msg: e.to_string(),
        }),
    }
}

/// Replaces `file` atomically via a unique temp file in the same directory,
/// preserving existing file permissions.
fn save_atomic(file: &Path, text: &str) -> Result<(), Error> {
    let err = |path: &Path, e: std::io::Error| Error::Config {
        path: path.to_owned(),
        msg: e.to_string(),
    };
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err(dir, e))?;
    }
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("config.toml");
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = file.with_file_name(format!(".{name}.{}.{seq}.tmp", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| err(&tmp, e))?;
    if let Ok(m) = std::fs::metadata(file) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    if let Err(e) = std::fs::rename(&tmp, file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(file, e));
    }
    Ok(())
}

/// Inserts or replaces `[providers.<name>]` in `file` while preserving every
/// other line, comment, and formatting byte-for-byte.
pub fn write_provider(file: &Path, name: &str, patch: &Patch) -> Result<(), Error> {
    let text = read_or_empty(file)?;
    let existing = parse_patches(&text, file)?;
    let block = render_patch(name, patch);
    let out = splice_patch(&text, name, &block, existing.contains_key(name), file)?;
    validate_written(&out, name, file)?;
    save_atomic(file, &out)
}

fn validate_written(out: &str, name: &str, file: &Path) -> Result<(), Error> {
    let _: toml::Table = toml::from_str(out).map_err(|e| Error::Config {
        path: file.to_owned(),
        msg: e.to_string(),
    })?;
    let parsed = parse_patches(out, file)?;
    if !parsed.contains_key(name) {
        return Err(Error::Config {
            path: file.to_owned(),
            msg: format!("could not write providers.{name}"),
        });
    }
    Ok(())
}

fn append_block(text: &str, block: &str) -> String {
    let mut out = text.to_owned();
    if !out.is_empty() {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        if !out.ends_with("\n\n") {
            out.push('\n');
        }
    }
    out.push_str(block);
    if !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

fn splice_patch(
    text: &str,
    name: &str,
    block: &str,
    exists: bool,
    file: &Path,
) -> Result<String, Error> {
    let ranges = section_ranges(text, name);
    if ranges.is_empty() {
        if exists {
            return Err(Error::Config {
                path: file.to_owned(),
                msg: format!("edit providers.{name} by hand"),
            });
        }
        return Ok(append_block(text, block));
    }
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    // Remove extra scattered ranges in reverse order, then replace the first.
    for &(a, b) in ranges[1..].iter().rev() {
        lines.drain(a..b);
    }
    let (a, b) = ranges[0];
    let mut rep: Vec<String> = block.lines().map(str::to_owned).collect();
    if b < lines.len() {
        rep.push(String::new());
    }
    lines.splice(a..b, rep);
    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
}

/// Parses a TOML table header line (`[a.b]` or `[[a.b]]`) into its key path,
/// ignoring trailing `#` comments.
fn header_path(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') {
        return None;
    }
    let (array, rest) = if let Some(r) = trimmed.strip_prefix("[[") {
        (true, r)
    } else {
        (false, &trimmed[1..])
    };
    let close = if array { "]]" } else { "]" };
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    let bytes = rest.as_bytes();
    let mut end = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_double {
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_double = false;
            }
        } else if in_single {
            if b == b'\'' {
                in_single = false;
            }
        } else if b == b'"' {
            in_double = true;
        } else if b == b'\'' {
            in_single = true;
        } else if bytes[i..].starts_with(close.as_bytes()) {
            let trailing = rest[i + close.len()..].trim();
            if trailing.is_empty() || trailing.starts_with('#') {
                end = Some(i);
            }
            break;
        }
        i += 1;
    }
    let inner = rest[..end?].trim();
    split_toml_path(inner)
}

fn split_toml_path(inner: &str) -> Option<Vec<String>> {
    let mut parts = Vec::new();
    let mut chars = inner.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        let &ch = chars.peek()?;
        let seg = if ch == '"' {
            chars.next();
            let mut s = String::new();
            let mut esc = false;
            for c in chars.by_ref() {
                if esc {
                    s.push(match c {
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => other,
                    });
                    esc = false;
                } else if c == '\\' {
                    esc = true;
                } else if c == '"' {
                    break;
                } else {
                    s.push(c);
                }
            }
            s
        } else if ch == '\'' {
            chars.next();
            let mut s = String::new();
            for c in chars.by_ref() {
                if c == '\'' {
                    break;
                }
                s.push(c);
            }
            s
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c == '.' || c.is_whitespace() {
                    break;
                }
                s.push(c);
                chars.next();
            }
            if s.is_empty() {
                return None;
            }
            s
        };
        parts.push(seg);
        while chars.peek().is_some_and(|c| c.is_whitespace()) {
            chars.next();
        }
        match chars.peek() {
            Some('.') => {
                chars.next();
            }
            None => return Some(parts),
            _ => return None,
        }
    }
}

fn belongs_to_provider(path: &[String], name: &str) -> bool {
    path.len() >= 2 && path[0] == "providers" && path[1] == name
}

fn section_ranges(text: &str, name: &str) -> Vec<(usize, usize)> {
    let lines: Vec<&str> = text.lines().collect();
    let mut ranges = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if header_path(lines[i]).is_some_and(|p| belongs_to_provider(&p, name)) {
            let start = i;
            i += 1;
            while i < lines.len() {
                if let Some(p) = header_path(lines[i])
                    && !belongs_to_provider(&p, name)
                {
                    break;
                }
                i += 1;
            }
            ranges.push((start, i));
        } else {
            i += 1;
        }
    }
    ranges
}

/// Renders one `[providers.<name>]` table and any nested headers/models tables.
pub(crate) fn render_patch(name: &str, patch: &Patch) -> String {
    let key = toml_key(name);
    let mut o = format!("[providers.{key}]\n");
    if let Some(wire) = patch.wire {
        o.push_str(&format!("wire = {}\n", toml_str(wire.as_str())));
    }
    if let Some(base_url) = &patch.base_url {
        o.push_str(&format!("base_url = {}\n", toml_str(base_url)));
    }
    if let Some(auth) = &patch.auth {
        o.push_str(&format!("auth = {}\n", render_auth(auth)));
    }
    if let Some(style) = patch.style {
        o.push_str(&format!("style = {}\n", toml_str(style_str(style))));
    }
    if let Some(discovery) = patch.discovery {
        o.push_str(&format!("discovery = {}\n", toml_str(discovery.as_str())));
    }
    if patch.headers.as_ref().is_some_and(|h| h.is_empty()) {
        o.push_str("headers = {}\n");
    }
    if patch.models.as_ref().is_some_and(|m| m.is_empty()) {
        o.push_str("models = []\n");
    }
    if let Some(headers) = &patch.headers
        && !headers.is_empty()
    {
        o.push_str(&format!("\n[providers.{key}.headers]\n"));
        for (k, v) in headers {
            o.push_str(&format!("{} = {}\n", toml_key(k), toml_str(v)));
        }
    }
    if let Some(models) = &patch.models
        && !models.is_empty()
    {
        for m in models {
            o.push_str(&format!("\n[[providers.{key}.models]]\n"));
            render_model(&mut o, m);
        }
    }
    o
}

fn render_auth(auth: &AuthSpec) -> String {
    match &auth.header {
        Some(h) => format!(
            "{{ env = {}, header = {} }}",
            toml_str(&auth.env),
            toml_str(h)
        ),
        None => format!("{{ env = {} }}", toml_str(&auth.env)),
    }
}

fn render_model(o: &mut String, m: &Model) {
    o.push_str(&format!("id = {}\n", toml_str(&m.id)));
    if let Some(p) = m.price {
        o.push_str(&format!("price = {}\n", render_price(p)));
    }
    if let Some(n) = m.max_output {
        o.push_str(&format!("max_output = {n}\n"));
    }
    if let Some(n) = m.context {
        o.push_str(&format!("context = {n}\n"));
    }
    if let Some(e) = &m.effort {
        o.push_str(&format!("effort = {}\n", toml_str(e.as_str())));
    }
    if let Some(list) = &m.efforts {
        let items: Vec<String> = list.iter().map(|e| toml_str(e.as_str())).collect();
        o.push_str(&format!("efforts = [{}]\n", items.join(", ")));
    }
    if let Some(d) = &m.default {
        o.push_str(&format!("default = {}\n", toml_str(d.as_str())));
    }
    if m.mandatory {
        o.push_str("mandatory = true\n");
    }
    if let Some(r) = m.reasoning {
        o.push_str(&format!("reasoning = {r}\n"));
    }
    if let Some(w) = m.wire {
        o.push_str(&format!("wire = {}\n", toml_str(w.as_str())));
    }
}

fn render_price(p: Price) -> String {
    let mut parts = vec![
        format!("input = {}", toml_float(p.input)),
        format!("output = {}", toml_float(p.output)),
    ];
    if p.cache_read != 0.0 {
        parts.push(format!("cache_read = {}", toml_float(p.cache_read)));
    }
    if p.cache_write != 0.0 {
        parts.push(format!("cache_write = {}", toml_float(p.cache_write)));
    }
    format!("{{ {} }}", parts.join(", "))
}

fn toml_float(v: f64) -> String {
    let s = v.to_string();
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

fn style_str(s: Style) -> &'static str {
    s.as_str()
}

fn toml_key(k: &str) -> String {
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        k.to_owned()
    } else {
        toml_str(k)
    }
}

fn toml_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn header_path_handles_multibyte_utf8_without_panicking() {
        assert_eq!(
            header_path("[providers.café]"),
            Some(vec!["providers".into(), "café".into()])
        );
        assert_eq!(
            header_path("[providers.\"café\"] # 日本語"),
            Some(vec!["providers".into(), "café".into()])
        );
        assert_eq!(
            header_path("[[providers.🚀.models]]"),
            Some(vec!["providers".into(), "🚀".into(), "models".into()])
        );
    }

    #[test]
    fn render_patch_emits_empty_models_before_headers_subtable() {
        let mut headers = BTreeMap::new();
        headers.insert("x-team".into(), "core".into());
        let patch = Patch {
            headers: Some(headers),
            models: Some(Vec::new()),
            ..Patch::default()
        };
        let rendered = render_patch("acme", &patch);
        let models_pos = rendered.find("models = []");
        let headers_pos = rendered.find("[providers.acme.headers]");
        assert!(models_pos.is_some() && headers_pos.is_some(), "{rendered}");
        assert!(models_pos < headers_pos, "{rendered}");
        let parsed = parse_patches(&rendered, Path::new("config.toml"));
        assert!(parsed.is_ok(), "{rendered}: {parsed:?}");
        if let Ok(map) = parsed {
            assert_eq!(map.get("acme"), Some(&patch));
        }
    }
}
