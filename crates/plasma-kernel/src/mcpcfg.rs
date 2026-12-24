use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::prompt;

#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    mcp: BTreeMap<String, plasma_mcp::File>,
}

#[derive(Debug, Clone)]
pub struct Found {
    pub name: String,
    pub file: PathBuf,
    pub cfg: plasma_mcp::File,
}

#[derive(Debug, Default)]
pub struct Resolved {
    pub run: Vec<plasma_mcp::ServerCfg>,
    pub off: Vec<(String, String)>,
}

pub fn find(cwd: &Path) -> Result<Vec<Found>, String> {
    find_layers(&prompt::layers(cwd))
}

pub fn find_layers(layers: &[PathBuf]) -> Result<Vec<Found>, String> {
    let mut out: Vec<Found> = Vec::new();
    for dir in layers {
        let file = dir.join("config.toml");
        if !file.is_file() {
            continue;
        }
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let doc: Doc = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        for (name, cfg) in doc.mcp {
            out.retain(|f| f.name != name);
            out.push(Found {
                name,
                file: file.clone(),
                cfg,
            });
        }
    }
    Ok(out)
}

pub fn select<'a>(all: &'a [Found], name: &str) -> Result<Option<&'a Found>, String> {
    let mut matches = all.iter().filter(|f| f.name == name);
    let first = matches.next();
    if matches.next().is_some() {
        return Err(format!(
            "multiple MCP servers named `{name}`; edit the intended config file (see plasma mcp list --json)"
        ));
    }
    Ok(first)
}

fn one(f: &Found, res: &mut Resolved) -> Result<(), String> {
    let env = |k: &str| std::env::var(k).ok();
    let server = plasma_mcp::parse(&f.name, f.cfg.clone(), &env)
        .map_err(|e| format!("{}: {e}", f.file.display()))?;
    match server {
        Some(s) => res.run.push(s),
        None => res
            .off
            .push((f.name.clone(), "set enabled = true to run it".into())),
    }
    Ok(())
}

pub fn resolve(all: &[Found]) -> Result<Resolved, String> {
    let mut res = Resolved::default();
    for f in all {
        one(f, &mut res)?;
    }
    Ok(res)
}

pub fn resolve_each(all: &[Found]) -> Resolved {
    let mut res = Resolved::default();
    for f in all {
        if let Err(why) = one(f, &mut res) {
            res.off.push((f.name.clone(), why));
        }
    }
    res
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Global,
    Project,
}

pub fn layer_file(layer: Layer, cwd: &Path) -> Result<PathBuf, String> {
    Ok(match layer {
        Layer::Global => prompt::global().ok_or("set HOME")?.join("config.toml"),
        Layer::Project => prompt::root(cwd).join(".plasma").join("config.toml"),
    })
}

#[derive(Debug, Clone, Default)]
pub struct Draft {
    pub name: String,
    pub url: Option<String>,
    pub headers: Vec<(String, String)>,
    pub command: Option<String>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub tools: Option<Vec<String>>,
    pub timeout_s: Option<u64>,
}

pub fn creds_dir() -> Option<PathBuf> {
    plasma_store::default_dir().map(|d| d.join("credentials"))
}

fn slug(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn shown(p: &Path) -> String {
    match plasma_store::home_dir().and_then(|h| p.strip_prefix(h).ok().map(Path::to_owned)) {
        Some(rel) => format!("~/{}", rel.display()),
        None => p.display().to_string(),
    }
}

fn private(file: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    let dir = file.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(dir).map_err(err)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        tmp.as_file()
            .set_permissions(std::fs::Permissions::from_mode(0o600))
            .map_err(err)?;
    }
    tmp.as_file_mut()
        .write_all(text.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(err)?;
    tmp.persist(file).map_err(|e| err(e.error))?;
    Ok(())
}

fn secure(creds: &Path, name: &str, key: &str, raw: &str) -> Result<String, String> {
    if raw.contains("${") {
        return Ok(raw.to_owned());
    }
    if let Some(p) = raw.strip_prefix("@file:").or_else(|| raw.strip_prefix('@')) {
        return Ok(format!("${{file:{p}}}"));
    }
    if raw.is_empty() {
        return Ok(String::new());
    }
    let srv = slug(name);
    let file = creds.join(format!("mcp-{}-{srv}-{}", srv.len(), slug(key)));
    private(&file, raw)?;
    Ok(format!("${{file:{}}}", shown(&file)))
}

fn word(s: &str, what: &str, first_digit: bool) -> Result<(), String> {
    let ok = !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || (what == "header" && c == '-'))
        && (first_digit || !s.starts_with(|c: char| c.is_ascii_digit()));
    if ok {
        Ok(())
    } else {
        Err(format!("`{s}` is not a valid {what} name"))
    }
}

fn build(creds: &Path, d: &Draft) -> Result<plasma_mcp::File, String> {
    let mut f = plasma_mcp::File {
        url: d.url.clone(),
        command: d.command.clone(),
        args: d.args.clone(),
        tools: d.tools.clone().filter(|t| !t.is_empty()),
        timeout_s: d.timeout_s,
        ..plasma_mcp::File::default()
    };
    for (k, v) in &d.headers {
        word(k, "header", true)?;
        if v.contains(['\r', '\n']) {
            return Err(format!("header {k} has a line break"));
        }
        f.headers.insert(k.clone(), v.clone());
    }
    for (k, v) in &d.env {
        word(k, "environment variable", false)?;
        f.env.insert(k.clone(), v.clone());
    }
    if f.command.as_deref().is_some_and(|c| c.trim().is_empty()) {
        return Err("command is empty".into());
    }
    plasma_mcp::parse_with(&d.name, f.clone(), &|_| Some(String::new()), false)?;
    for (k, v) in f.headers.iter_mut().chain(f.env.iter_mut()) {
        *v = secure(creds, &d.name, k, v)?;
    }
    Ok(f)
}

fn build_table(f: &plasma_mcp::File) -> Result<toml_edit::Table, String> {
    let mut t = toml_edit::Table::new();
    if let Some(c) = &f.command {
        t["command"] = toml_edit::value(c.as_str());
    }
    if !f.args.is_empty() {
        let mut arr = toml_edit::Array::new();
        for a in &f.args {
            arr.push(a.as_str());
        }
        t["args"] = toml_edit::value(arr);
    }
    if let Some(c) = &f.cwd {
        t["cwd"] = toml_edit::value(c.to_string_lossy().as_ref());
    }
    if let Some(u) = &f.url {
        t["url"] = toml_edit::value(u.as_str());
    }
    if let Some(e) = f.enabled {
        t["enabled"] = toml_edit::value(e);
    }
    if let Some(tools) = &f.tools {
        let mut arr = toml_edit::Array::new();
        for item in tools {
            arr.push(item.as_str());
        }
        t["tools"] = toml_edit::value(arr);
    }
    if let Some(timeout) = f.timeout_s {
        let n =
            i64::try_from(timeout).map_err(|_| format!("timeout_s `{timeout}` is too large"))?;
        t["timeout_s"] = toml_edit::value(n);
    }
    for (title, m) in [("env", &f.env), ("headers", &f.headers)] {
        if m.is_empty() {
            continue;
        }
        let mut sub = toml_edit::Table::new();
        for (k, v) in m {
            sub[k.as_str()] = toml_edit::value(v.as_str());
        }
        t[title] = toml_edit::Item::Table(sub);
    }
    if let Some(c) = &f.oauth {
        let mut sub = toml_edit::Table::new();
        sub["client_id"] = toml_edit::value(c.client_id.as_str());
        if let Some(s) = &c.client_secret {
            sub["client_secret"] = toml_edit::value(s.as_str());
        }
        if let Some(p) = c.callback_port {
            sub["callback_port"] = toml_edit::value(i64::from(p));
        }
        t["oauth"] = toml_edit::Item::Table(sub);
    }
    Ok(t)
}

fn read(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

pub fn save(file: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let resolved = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
    let file = resolved.as_path();
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    let dir = match file.parent() {
        Some(p) if !p.as_os_str().is_empty() => {
            std::fs::create_dir_all(p).map_err(err)?;
            p
        }
        _ => Path::new("."),
    };
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(err)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::metadata(file)
            .map(|m| m.permissions())
            .unwrap_or_else(|_| std::fs::Permissions::from_mode(0o600));
        let _ = tmp.as_file().set_permissions(perms);
    }
    #[cfg(not(unix))]
    if let Ok(m) = std::fs::metadata(file) {
        let _ = tmp.as_file().set_permissions(m.permissions());
    }
    tmp.as_file_mut()
        .write_all(text.as_bytes())
        .and_then(|()| tmp.as_file().sync_all())
        .map_err(err)?;
    tmp.persist(file).map_err(|e| err(e.error))?;
    Ok(())
}

fn max_position(table: &toml_edit::Table) -> isize {
    let mut max = table.position().unwrap_or(0);
    for (_, item) in table.iter() {
        match item {
            toml_edit::Item::Table(sub) => max = max.max(max_position(sub)),
            toml_edit::Item::ArrayOfTables(arr) => {
                for sub in arr.iter() {
                    max = max.max(max_position(sub));
                }
            }
            _ => {}
        }
    }
    max
}

fn assign_positions(table: &mut toml_edit::Table, next: &mut isize) {
    table.set_position(Some(*next));
    *next += 1;
    for (_, item) in table.iter_mut() {
        if let Some(sub) = item.as_table_mut() {
            assign_positions(sub, next);
        }
    }
}

fn put(file: &Path, name: &str, f: &plasma_mcp::File) -> Result<(), String> {
    let text = read(file)?;
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("{}: {e}", file.display()))?;
    let mut next_pos = max_position(doc.as_table()) + 1;
    let mut table = build_table(f)?;
    if doc.get("mcp").is_none() {
        let mut mcp = toml_edit::Table::new();
        mcp.set_implicit(true);
        doc["mcp"] = toml_edit::Item::Table(mcp);
    }
    let mcp_item = doc
        .get_mut("mcp")
        .ok_or_else(|| format!("{}: could not write mcp.{name}", file.display()))?;
    if let Some(inline) = mcp_item.as_inline_table_mut() {
        inline.insert(
            name,
            toml_edit::Value::InlineTable(table.into_inline_table()),
        );
    } else if let Some(mcp) = mcp_item.as_table_mut() {
        if mcp.is_dotted() {
            mcp.set_dotted(false);
            mcp.set_implicit(true);
        }
        if let Some(pos) = mcp
            .get(name)
            .and_then(toml_edit::Item::as_table)
            .and_then(toml_edit::Table::position)
        {
            table.set_position(Some(pos));
        } else {
            assign_positions(&mut table, &mut next_pos);
        }
        mcp.insert(name, toml_edit::Item::Table(table));
    } else {
        return Err(format!("{}: mcp is not a table", file.display()));
    }
    let mut out = doc.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let parsed: Doc = toml::from_str(&out).map_err(|e| format!("{}: {e}", file.display()))?;
    if !parsed.mcp.contains_key(name) {
        return Err(format!("{}: could not write mcp.{name}", file.display()));
    }
    save(file, &out)
}

pub fn add(
    cwd: &Path,
    creds: &Path,
    d: &Draft,
    layer: Option<Layer>,
    replace: bool,
) -> Result<PathBuf, String> {
    let all = find(cwd)?;
    let cur = select(&all, &d.name)?;
    if cur.is_some() && !replace {
        return Err(format!("mcp server `{}` already exists", d.name));
    }
    let file = match (layer, cur) {
        (Some(l), _) => layer_file(l, cwd)?,
        (None, Some(c)) => c.file.clone(),
        (None, None) => layer_file(Layer::Global, cwd)?,
    };
    let mut f = build(creds, d)?;
    if f.url.is_some() {
        f.oauth = cur.and_then(|c| c.cfg.oauth.clone());
    }
    put(&file, &d.name, &f)?;
    Ok(file)
}

pub fn remove(cwd: &Path, creds: &Path, name: &str) -> Result<Option<PathBuf>, String> {
    let all = find(cwd)?;
    let Some(f) = select(&all, name)? else {
        return Ok(None);
    };
    let text = read(&f.file)?;
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("{}: {e}", f.file.display()))?;
    let removed = doc
        .get_mut("mcp")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|mcp| mcp.remove(name));
    if removed.is_none() {
        return Err(format!("{}: edit mcp.{name} by hand", f.file.display()));
    }
    if doc
        .get("mcp")
        .and_then(toml_edit::Item::as_table_like)
        .is_some_and(toml_edit::TableLike::is_empty)
    {
        doc.remove("mcp");
    }
    let mut out = doc.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    toml::from_str::<Doc>(&out).map_err(|e| format!("{}: {e}", f.file.display()))?;
    save(&f.file, &out)?;
    let srv = slug(name);
    for (key, val) in f.cfg.headers.iter().chain(f.cfg.env.iter()) {
        let key_slug = slug(key);
        let _ = std::fs::remove_file(creds.join(format!("mcp-{}-{srv}-{key_slug}", srv.len())));
        let legacy = creds.join(format!("mcp-{srv}-{key_slug}"));
        if val.contains(&format!("mcp-{srv}-{key_slug}")) {
            let _ = std::fs::remove_file(legacy);
        }
    }
    let _ = plasma_mcp::forget_login(creds, name);
    Ok(Some(f.file.clone()))
}

pub fn set_enabled(cwd: &Path, name: &str, on: bool) -> Result<bool, String> {
    let all = find(cwd)?;
    let Some(f) = select(&all, name)? else {
        return Ok(false);
    };
    let text = read(&f.file)?;
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("{}: {e}", f.file.display()))?;
    let server = doc
        .get_mut("mcp")
        .and_then(toml_edit::Item::as_table_like_mut)
        .and_then(|mcp| mcp.get_mut(name))
        .ok_or_else(|| format!("{}: edit mcp.{name} by hand", f.file.display()))?;
    if let Some(tbl) = server.as_table_mut()
        && tbl.is_implicit()
    {
        tbl.set_implicit(false);
    }
    let target = server
        .as_table_like_mut()
        .ok_or_else(|| format!("{}: edit mcp.{name} by hand", f.file.display()))?;
    let mut val = toml_edit::Value::from(on);
    if let Some(old) = target.get("enabled").and_then(toml_edit::Item::as_value) {
        *val.decor_mut() = old.decor().clone();
    }
    target.insert("enabled", toml_edit::Item::Value(val));
    let mut out = doc.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    toml::from_str::<Doc>(&out).map_err(|e| format!("{}: {e}", f.file.display()))?;
    save(&f.file, &out)?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    const SEED: &str = "# my settings\nmodel = \"x\"   # keep\n\n[mcp.old]\nurl = \"https://old.test/mcp\"\n\n[[rule]]\ntool = \"bash\"\npattern = \"ls\"\naction = \"allow\"\n";

    fn http(name: &str, auth: &str) -> Draft {
        Draft {
            name: name.into(),
            url: Some("https://x.test/mcp".into()),
            headers: vec![("Authorization".into(), auth.into())],
            ..Draft::default()
        }
    }

    #[test]
    fn writes_keep_every_other_byte_and_secrets_stay_out_of_config() -> R {
        let dir = tempfile::tempdir()?;
        let creds = dir.path().join("creds");
        let file = dir.path().join(".plasma/config.toml");
        std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
        std::fs::write(&file, SEED)?;
        add(
            dir.path(),
            &creds,
            &http("new", "Bearer tok-123"),
            Some(Layer::Project),
            false,
        )?;
        let text = std::fs::read_to_string(&file)?;
        assert!(text.starts_with(SEED.trim_end_matches('\n')), "{text}");
        assert!(!text.contains("tok-123"), "{text}");
        assert!(
            text.contains("[mcp.new.headers]") && text.contains("${file:"),
            "{text}"
        );
        let secret = std::fs::read_dir(&creds)?
            .next()
            .ok_or("no secret file")??
            .path();
        assert_eq!(std::fs::read_to_string(&secret)?, "Bearer tok-123");
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&secret)?.permissions())
                & 0o777,
            0o600
        );
        let all = find(dir.path())?;
        assert!(all.iter().any(|f| f.name == "new"));
        assert!(
            add(
                dir.path(),
                &creds,
                &http("new", "x"),
                Some(Layer::Project),
                false
            )
            .is_err()
        );
        remove(dir.path(), &creds, "new")?;
        assert_eq!(std::fs::read_to_string(&file)?, SEED);
        assert_eq!(std::fs::read_dir(&creds)?.count(), 0);
        Ok(())
    }

    #[test]
    fn replacing_an_http_server_keeps_its_oauth_client() -> R {
        let dir = tempfile::tempdir()?;
        let creds = dir.path().join("creds");
        let file = dir.path().join(".plasma/config.toml");
        std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;
        std::fs::write(
            &file,
            "[mcp.gh]\nurl = \"https://old.test/mcp\"\noauth = { client_id = \"app\", client_secret = \"${file:~/secret}\", callback_port = 8765 }\n",
        )?;
        let old = find(dir.path())?.pop().ok_or("no server")?.cfg.oauth;
        let http = Draft {
            headers: Vec::new(),
            ..http("gh", "")
        };
        add(dir.path(), &creds, &http, None, true)?;
        let new = find(dir.path())?.pop().ok_or("no server")?.cfg;
        assert_eq!(new.url.as_deref(), Some("https://x.test/mcp"));
        assert!(old.is_some());
        assert_eq!(new.oauth, old);

        let stdio = Draft {
            name: "gh".into(),
            command: Some("server".into()),
            ..Draft::default()
        };
        add(dir.path(), &creds, &stdio, None, true)?;
        let new = find(dir.path())?.pop().ok_or("no server")?.cfg;
        assert_eq!(new.oauth, None);
        Ok(())
    }

    #[test]
    fn inner_layer_replaces_outer_server_of_same_name() -> R {
        let dir = tempfile::tempdir()?;
        let global = dir.path().join("global");
        let root = dir.path().join("project");
        let project = root.join(".plasma");
        std::fs::create_dir_all(&global)?;
        std::fs::create_dir_all(&project)?;
        std::fs::write(
            global.join("config.toml"),
            "[mcp.guard]\ncommand='global-command'\n",
        )?;
        let layers = [global, project.clone()];

        std::fs::write(
            project.join("config.toml"),
            "[mcp.guard]\ncommand='project-command'\n",
        )?;
        let found = find_layers(&layers)?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].file, project.join("config.toml"));
        assert_eq!(found[0].cfg.command.as_deref(), Some("project-command"));
        let resolved = resolve_each(&found);
        assert_eq!(resolved.run.len(), 1);
        assert!(resolved.off.is_empty());
        assert_eq!(resolved.run[0].transport.label(), "stdio project-command");

        std::fs::write(
            project.join("config.toml"),
            "[mcp.guard]\ncommand='project-command'\nenabled=false\n",
        )?;
        let found = find_layers(&layers)?;
        assert_eq!(found.len(), 1);
        let resolved = resolve_each(&found);
        assert!(resolved.run.is_empty());
        assert_eq!(resolved.off.len(), 1);
        assert_eq!(resolved.off[0].1, "set enabled = true to run it");
        Ok(())
    }

    #[test]
    fn bad_input_is_refused_before_anything_is_written() -> R {
        let dir = tempfile::tempdir()?;
        let creds = dir.path().join("creds");
        let bad = |d: Draft| add(dir.path(), &creds, &d, Some(Layer::Project), false).is_err();
        assert!(bad(http("a b", "x")));
        assert!(bad(Draft {
            name: "a".into(),
            url: Some("ftp://x".into()),
            ..Draft::default()
        }));
        assert!(bad(Draft {
            name: "a".into(),
            command: Some(" ".into()),
            ..Draft::default()
        }));
        assert!(bad(Draft {
            headers: vec![("Bad Name".into(), "v".into())],
            ..http("a", "x")
        }));
        assert!(!dir.path().join(".plasma").exists());
        assert!(!creds.exists());
        Ok(())
    }

    #[test]
    fn toml_edit_handles_inline_tables_dotted_keys_and_set_enabled() -> R {
        let dir = tempfile::tempdir()?;
        let creds = dir.path().join("creds");
        let file = dir.path().join(".plasma/config.toml");
        std::fs::create_dir_all(file.parent().ok_or("no parent")?)?;

        std::fs::write(
            &file,
            "# keep comment\nmcp = { alpha = { url = \"https://a.test/mcp\" } }\n",
        )?;
        assert!(set_enabled(dir.path(), "alpha", false)?);
        let found = find_layers(&[dir.path().join(".plasma")])?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].cfg.enabled, Some(false));
        assert!(std::fs::read_to_string(&file)?.contains("# keep comment"));

        add(
            dir.path(),
            &creds,
            &http("beta", "Bearer tok"),
            Some(Layer::Project),
            false,
        )?;
        let found = find_layers(&[dir.path().join(".plasma")])?;
        assert_eq!(found.len(), 2);
        remove(dir.path(), &creds, "alpha")?;
        let found = find_layers(&[dir.path().join(".plasma")])?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "beta");

        std::fs::write(&file, "mcp.dotted.url = \"https://d.test/mcp\"\n")?;
        assert!(set_enabled(dir.path(), "dotted", false)?);
        let found = find_layers(&[dir.path().join(".plasma")])?;
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].cfg.enabled, Some(false));
        remove(dir.path(), &creds, "dotted")?;
        assert!(find_layers(&[dir.path().join(".plasma")])?.is_empty());
        Ok(())
    }
}
