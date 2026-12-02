//! `[mcp.<name>]` tables across the `.plasma` layers: finding, resolving and
//! edit-preserving writes. A typed secret never reaches `config.toml`: it is
//! kept in a mode 0600 file and the table holds a `${file:PATH}` reference.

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

/// Every table of every layer, outermost first; an inner layer replaces an
/// outer table of the same name.
pub fn find(cwd: &Path) -> Result<Vec<Found>, String> {
    find_layers(&prompt::layers(cwd))
}

fn find_layers(layers: &[PathBuf]) -> Result<Vec<Found>, String> {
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

/// Validates every table; the first bad one is an error.
pub fn resolve(all: &[Found]) -> Result<Resolved, String> {
    let mut res = Resolved::default();
    for f in all {
        one(f, &mut res)?;
    }
    Ok(res)
}

/// `resolve`, where a bad table is a server that does not run, with the
/// reason, so one broken entry cannot stop the others.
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

/// What to write. Values may hold a literal secret, a `${VAR}` reference or
/// `@file:PATH`.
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

fn unique_tmp(file: &Path) -> PathBuf {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let name = file
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".to_owned());
    file.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()))
}

fn private(file: &Path, text: &str) -> Result<(), String> {
    use std::io::Write;
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    let dir = file.parent().ok_or("no parent directory")?;
    std::fs::create_dir_all(dir).map_err(err)?;
    let tmp = unique_tmp(file);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&tmp).map_err(err)?;
    if let Err(e) = f.write_all(text.as_bytes()).and_then(|()| f.flush()) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    drop(f);
    if let Err(e) = std::fs::rename(&tmp, file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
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
    let file = creds.join(format!("mcp-{}-{}", slug(name), slug(key)));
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

fn q(s: &str) -> String {
    crate::config_edit::escape_toml_string(s)
}

fn key(k: &str) -> String {
    if !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        k.to_owned()
    } else {
        q(k)
    }
}

fn list(v: &[String]) -> String {
    format!(
        "[{}]",
        v.iter().map(|s| q(s)).collect::<Vec<_>>().join(", ")
    )
}

fn render(name: &str, f: &plasma_mcp::File) -> String {
    let mut o = format!("[mcp.{name}]\n");
    if let Some(c) = &f.command {
        o.push_str(&format!("command = {}\n", q(c)));
    }
    if !f.args.is_empty() {
        o.push_str(&format!("args = {}\n", list(&f.args)));
    }
    if let Some(c) = &f.cwd {
        o.push_str(&format!("cwd = {}\n", q(&c.to_string_lossy())));
    }
    if let Some(u) = &f.url {
        o.push_str(&format!("url = {}\n", q(u)));
    }
    if let Some(e) = f.enabled {
        o.push_str(&format!("enabled = {e}\n"));
    }
    if let Some(t) = &f.tools {
        o.push_str(&format!("tools = {}\n", list(t)));
    }
    if let Some(t) = f.timeout_s {
        o.push_str(&format!("timeout_s = {t}\n"));
    }
    for (title, m) in [("env", &f.env), ("headers", &f.headers)] {
        if m.is_empty() {
            continue;
        }
        o.push_str(&format!("\n[mcp.{name}.{title}]\n"));
        for (k, v) in m {
            o.push_str(&format!("{} = {}\n", key(k), q(v)));
        }
    }
    o
}

fn header_of(line: &str) -> Option<&str> {
    crate::config_edit::header(line)
}

fn is_server_header(header: &str, own: &str, sub: &str) -> bool {
    header == own || header.starts_with(sub)
}

/// Every `[mcp.<name>]` and `[mcp.<name>.*]` section range in `text`, in order,
/// so scattered subtables (e.g. `[mcp.foo.env]` separated by another table) are
/// replaced or removed cleanly without leaving stale subtables behind.
fn ranges(text: &str, name: &str) -> Vec<(usize, usize)> {
    let own = format!("mcp.{name}");
    let sub = format!("mcp.{name}.");
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if header_of(lines[i]).is_some_and(|h| is_server_header(h, &own, &sub)) {
            let a = i;
            i += 1;
            while i < lines.len()
                && header_of(lines[i]).is_none_or(|h| is_server_header(h, &own, &sub))
            {
                i += 1;
            }
            out.push((a, i));
        } else {
            i += 1;
        }
    }
    out
}

fn range(text: &str, name: &str) -> Option<(usize, usize)> {
    ranges(text, name).into_iter().next()
}

fn read(file: &Path) -> Result<String, String> {
    match std::fs::read_to_string(file) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// Replaces `file` with `text` through a temp file, keeping its permissions.
pub fn save(file: &Path, text: &str) -> Result<(), String> {
    let err = |e: std::io::Error| format!("{}: {e}", file.display());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let tmp = unique_tmp(file);
    if let Err(e) = std::fs::write(&tmp, text) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("{}: {e}", tmp.display()));
    }
    if let Ok(m) = std::fs::metadata(file) {
        let _ = std::fs::set_permissions(&tmp, m.permissions());
    }
    if let Err(e) = std::fs::rename(&tmp, file) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err(e));
    }
    Ok(())
}

fn defines(text: &str, name: &str) -> bool {
    toml::from_str::<Doc>(text).is_ok_and(|d| d.mcp.contains_key(name))
}

fn put(file: &Path, name: &str, f: &plasma_mcp::File) -> Result<(), String> {
    let text = read(file)?;
    let block = render(name, f);
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let found = ranges(&text, name);
    if !found.is_empty() {
        // Remove any scattered trailing subtables first (in reverse order),
        // then replace the first section with the complete rendered block.
        for &(a, b) in found.iter().skip(1).rev() {
            lines.drain(a..b);
        }
        let (a, b) = found[0];
        let mut rep: Vec<String> = block.lines().map(str::to_owned).collect();
        if b < lines.len() {
            rep.push(String::new());
        }
        lines.splice(a..b, rep);
    } else if defines(&text, name) {
        return Err(format!("{}: edit mcp.{name} by hand", file.display()));
    } else {
        if !lines.is_empty() && lines.last().is_some_and(|l| !l.trim().is_empty()) {
            lines.push(String::new());
        }
        lines.extend(block.lines().map(str::to_owned));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    let doc: Doc = toml::from_str(&out).map_err(|e| format!("{}: {e}", file.display()))?;
    if !doc.mcp.contains_key(name) {
        return Err(format!("{}: could not write mcp.{name}", file.display()));
    }
    save(file, &out)
}

/// Writes one table to `layer`, or to the layer that holds it when `layer` is
/// None and it exists, else to the global one. `replace` false refuses an
/// existing name.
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
    let f = build(creds, d)?;
    put(&file, &d.name, &f)?;
    Ok(file)
}

/// Drops the table from the layer that defines it and the credential files
/// the server kept; None when no layer has it.
pub fn remove(cwd: &Path, creds: &Path, name: &str) -> Result<Option<PathBuf>, String> {
    let all = find(cwd)?;
    let Some(f) = select(&all, name)? else {
        return Ok(None);
    };
    let text = read(&f.file)?;
    let found = ranges(&text, name);
    if found.is_empty() {
        return Err(format!("{}: edit mcp.{name} by hand", f.file.display()));
    }
    let mut keep: Vec<&str> = text.lines().collect();
    for &(a, b) in found.iter().rev() {
        keep.drain(a..b);
        if a > 0
            && keep.get(a - 1).is_some_and(|l| l.trim().is_empty())
            && keep.get(a).is_none_or(|l| l.trim().is_empty())
        {
            keep.remove(a - 1);
        }
    }
    let mut out = keep.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    toml::from_str::<Doc>(&out).map_err(|e| format!("{}: {e}", f.file.display()))?;
    save(&f.file, &out)?;
    // Remove only credential files belonging to this exact server (not sibling
    // servers sharing a prefix like `db` vs `db-prod`), plus its OAuth token file.
    let srv = slug(name);
    for key in f.cfg.headers.keys().chain(f.cfg.env.keys()) {
        let _ = std::fs::remove_file(creds.join(format!("mcp-{srv}-{}", slug(key))));
    }
    plasma_mcp::forget_login(creds, name);
    Ok(Some(f.file.clone()))
}

/// Sets `enabled` in the table; false when no layer has it.
pub fn set_enabled(cwd: &Path, name: &str, on: bool) -> Result<bool, String> {
    let all = find(cwd)?;
    let Some(f) = select(&all, name)? else {
        return Ok(false);
    };
    let text = read(&f.file)?;
    let (a, b) = range(&text, name)
        .ok_or_else(|| format!("{}: edit mcp.{name} by hand", f.file.display()))?;
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let own = format!("mcp.{name}");
    let line = format!("enabled = {on}");
    if let Some(hdr) = (a..b).find(|&i| header_of(&lines[i]) == Some(own.as_str())) {
        let end = (hdr + 1..b)
            .find(|&i| header_of(&lines[i]).is_some())
            .unwrap_or(b);
        match (hdr + 1..end).find(|&i| {
            lines[i]
                .trim_start()
                .strip_prefix("enabled")
                .is_some_and(|rest| rest.trim_start().starts_with('='))
        }) {
            Some(i) => lines[i] = line,
            None => lines.insert(hdr + 1, line),
        }
    } else {
        lines.splice(a..a, [format!("[{own}]"), line, String::new()]);
    }
    let mut out = lines.join("\n");
    out.push('\n');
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
}
