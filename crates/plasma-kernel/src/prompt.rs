use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
#[cfg(any(unix, windows))]
use std::{fs::File, io::Read};

#[cfg(unix)]
const AGENTS_BYTES: u64 = 16 * 1024;
#[cfg(any(unix, windows))]
const LAYER_FILE_BYTES: u64 = 128 * 1024;
#[cfg(any(unix, windows))]
const GIT_MARKER_BYTES: u64 = 8 * 1024;

const BASE: &str = "\
You are Plasma, a coding agent working in the user's terminal. Complete the user's request with the tools available, then stop.

# Tools
- Make independent tool calls in parallel.
- A denied tool call is final for that call; adjust instead of retrying it.

# Changes
- Search until you can name the next edit, then make it.
- Read relevant files before editing. Keep changes small and match local style.
- Do not add comments, abstractions or features nobody asked for.
- Run project checks before claiming success. Report failures.
- Treat unfamiliar files and changes as the user's work: never delete, revert or overwrite them without asking.
- Do not run destructive commands (reset --hard, force push, recursive delete) unless the user asked for that exact operation.
- Never commit or push unless asked.

# Output
- Lead with the result; no preamble. Use plain everyday words, not jargon.
- Routine replies: at most 3 short sentences—what works and what's left. Skip file/test lists unless needed or asked. No repeated recap.
- In design, recommend the simplest complete option and name what it removes. Ask only about decisions the user needs to make.

Project instructions below override these defaults.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    pub cwd: PathBuf,
    pub platform: String,
    pub date: String,
    pub git: bool,
    /// `SYSTEM.md` text that replaces the built-in prompt.
    pub base: Option<(PathBuf, String)>,
    pub instructions: Vec<(PathBuf, String)>,
}

impl Env {
    /// The innermost `SYSTEM.md` wins; `APPEND.md` from every layer follows
    /// the global and project `AGENTS.md` files, outermost first.
    pub fn detect(cwd: &Path) -> Result<Self, String> {
        let root = root(cwd);
        let layers = layers(cwd);
        let global = global();
        let resolved = cwd.canonicalize().ok();
        let checkout = resolved.as_deref().and_then(checkout);
        let agents = agents(cwd, &root, resolved.as_deref(), checkout);
        let read_layer = |l: &Path, name: &str| {
            let is_global = global.as_deref() == Some(l);
            let text = read_layer_file(l, Path::new(name), is_global)?;
            (!text.trim().is_empty()).then_some((l.join(name), text))
        };
        Ok(Self {
            cwd: cwd.to_owned(),
            platform: std::env::consts::OS.to_owned(),
            date: today(),
            git: checkout.is_some(),
            base: layers.iter().rev().find_map(|l| read_layer(l, "SYSTEM.md")),
            instructions: agents
                .into_iter()
                .chain(layers.iter().filter_map(|l| read_layer(l, "APPEND.md")))
                .collect(),
        })
    }
}

/// `~/.plasma`, the layer that applies everywhere.
pub fn global() -> Option<PathBuf> {
    plasma_store::home_dir().map(|h| h.join(".plasma"))
}

/// Project directories `plasma trust` listed, from `home/.plasma/trusted`.
pub(crate) fn trusted_in(home: &Path) -> Vec<PathBuf> {
    std::fs::read_to_string(home.join(".plasma").join("trusted"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// Project directories `plasma trust` listed, from `~/.plasma/trusted`.
pub fn trusted() -> Vec<PathBuf> {
    plasma_store::home_dir()
        .map(|h| trusted_in(&h))
        .unwrap_or_default()
}

/// Every `.plasma` folder that applies to `cwd`, outermost first: `~/.plasma`,
/// then each one between the home directory and `cwd`.
pub fn layers(cwd: &Path) -> Vec<PathBuf> {
    let nested = projects(cwd, &homes(), owner())
        .into_iter()
        .rev()
        .map(|d| d.join(".plasma"));
    global()
        .filter(|d| d.is_dir())
        .into_iter()
        .chain(nested)
        .collect()
}

/// Directories at or above `cwd`, below the home directory, holding a
/// `.plasma` folder owned by `uid`; innermost first. A folder another user
/// owns (`/tmp/.plasma`) is skipped.
fn projects<'a>(cwd: &'a Path, home: &[PathBuf], uid: Option<u32>) -> Vec<&'a Path> {
    cwd.ancestors()
        .take_while(|d| !home.iter().any(|h| h == d))
        .filter(|d| owned(&d.join(".plasma"), uid))
        .collect()
}

#[cfg(unix)]
fn owned(p: &Path, uid: Option<u32>) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(p).is_ok_and(|m| m.is_dir() && uid.is_none_or(|u| m.uid() == u))
}

#[cfg(not(unix))]
fn owned(p: &Path, _: Option<u32>) -> bool {
    p.is_dir()
}

/// The owner of `$HOME`, taken as the current user.
#[cfg(unix)]
fn owner() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    let home = plasma_store::home_dir()?;
    std::fs::metadata(home).ok().map(|m| m.uid())
}

#[cfg(not(unix))]
fn owner() -> Option<u32> {
    None
}

/// `$HOME` as set and as resolved, since a working directory reached through a
/// symlinked home (macOS `/var` -> `/private/var`) never equals the unresolved one.
fn homes() -> Vec<PathBuf> {
    let Some(h) = plasma_store::home_dir() else {
        return Vec::new();
    };
    let resolved = std::fs::canonicalize(&h).ok().filter(|r| *r != h);
    std::iter::once(h).chain(resolved).collect()
}

/// The nearest directory at or above `cwd` holding a `.plasma` folder, else
/// `cwd`. The home directory is never a project root.
pub fn root(cwd: &Path) -> PathBuf {
    projects(cwd, &homes(), owner())
        .first()
        .copied()
        .unwrap_or(cwd)
        .to_owned()
}

#[cfg(unix)]
fn agents(
    cwd: &Path,
    project: &Path,
    resolved: Option<&Path>,
    repo: Option<&Path>,
) -> Vec<(PathBuf, String)> {
    let mut rules = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut remaining = AGENTS_BYTES;
    let mut load = |display_dir: &Path, dir: &Path, scope: &Path| -> Option<()> {
        if remaining == 0 {
            return None;
        }
        let path = display_dir.join("AGENTS.md");
        let real = dir.join("AGENTS.md").canonicalize().ok()?;
        let relative = real.strip_prefix(scope).ok()?;
        if seen.contains(&real) {
            return None;
        }
        let text = read_rule(scope, relative)?;
        if text.len() as u64 > remaining || text.trim().is_empty() {
            return None;
        }
        remaining -= text.len() as u64;
        seen.insert(real);
        rules.push((path, text));
        Some(())
    };

    if let Some(dir) = global()
        && let Ok(scope) = dir.canonicalize()
    {
        load(&dir, &scope, &scope);
    }

    // The checkout bounds rule discovery, not settings, trust or tool permissions.
    if let (Some(dir), Some(repo)) = (resolved, repo) {
        let chain: Vec<_> = dir
            .ancestors()
            .take_while(|d| d.starts_with(repo))
            .collect();
        for d in chain.into_iter().rev() {
            load(if d == dir { cwd } else { d }, d, repo);
        }
    } else {
        if let Ok(scope) = project.canonicalize() {
            load(project, &scope, &scope);
        }
        if let Some(scope) = resolved {
            load(cwd, scope, scope);
        }
    }
    rules
}

#[cfg(not(unix))]
fn agents(_: &Path, _: &Path, _: Option<&Path>, _: Option<&Path>) -> Vec<(PathBuf, String)> {
    // Without a safe directory-relative open, skip direct rules.
    Vec::new()
}

#[cfg(unix)]
fn read_rule(scope: &Path, relative: &Path) -> Option<String> {
    // Canonicalization resolves in-scope symlinks. Open each resolved component
    // without following links so replacements cannot redirect the read.
    let dir = open_absolute(scope, true)?;
    bounded_text(open_beneath(dir, relative, false)?, AGENTS_BYTES)
}

#[cfg(unix)]
fn open_absolute(path: &Path, directory: bool) -> Option<File> {
    let relative = path.strip_prefix("/").ok()?;
    open_beneath(File::open("/").ok()?, relative, directory)
}

#[cfg(unix)]
fn open_beneath(mut dir: File, path: &Path, directory: bool) -> Option<File> {
    use rustix::fs::{Mode, OFlags, openat};
    use std::path::Component;

    let mut parts = path.components().peekable();
    while let Some(part) = parts.next() {
        let Component::Normal(name) = part else {
            return None;
        };
        let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
        if directory || parts.peek().is_some() {
            flags |= OFlags::DIRECTORY;
        }
        dir = openat(&dir, name, flags, Mode::empty()).ok()?.into();
    }
    (directory || !path.as_os_str().is_empty()).then_some(dir)
}

#[cfg(any(unix, windows))]
fn bounded_text(file: File, limit: u64) -> Option<String> {
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    // Read one extra byte to detect growth after the size check.
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > limit {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// The date goes last: it is the only part that changes from day to day, so
/// everything before it stays a byte-stable, cacheable prefix.
pub fn build(env: &Env) -> String {
    let mut s = format!(
        "{}\n\n<env>\ncwd: {}\nplatform: {}\ngit: {}\n</env>",
        env.base.as_ref().map_or(BASE, |(_, t)| t.trim_end()),
        env.cwd.display(),
        env.platform,
        if env.git { "yes" } else { "no" },
    );
    for (p, text) in &env.instructions {
        s.push_str(&format!(
            "\n\n# {}\n{}",
            short(p, &env.cwd),
            text.trim_end()
        ));
    }
    s.push_str(&format!("\n\ndate: {}", env.date));
    s
}

/// `p` relative to `cwd` when inside it, else under `~`, else as is.
fn short(p: &Path, cwd: &Path) -> String {
    if let Ok(r) = p.strip_prefix(cwd) {
        return r.display().to_string();
    }
    let home = plasma_store::home_dir();
    match home.as_deref().and_then(|h| p.strip_prefix(h).ok()) {
        Some(r) => format!("~/{}", r.display()),
        None => p.display().to_string(),
    }
}

/// The first request's fixed prefix: the system prompt, every tool spec
/// the web settings enable and the `agent` tool.
pub fn prefix(system: &str, web: &plasma_tools::Web) -> String {
    let tools: Vec<serde_json::Value> = plasma_tools::all_with(web)
        .into_iter()
        .map(|t| serde_json::json!({ "name": t.name, "description": t.description, "input_schema": t.schema }))
        .chain([agent_spec()])
        .collect();
    format!("{system}{}", serde_json::Value::Array(tools))
}

fn agent_spec() -> serde_json::Value {
    let (desc, schema) = crate::agent::spec();
    serde_json::json!({ "name": crate::agent::NAME, "description": desc, "input_schema": schema })
}

pub fn estimate(s: &str) -> usize {
    s.len().div_ceil(4)
}

#[cfg(unix)]
pub(crate) fn checkout_root(cwd: &Path) -> Option<PathBuf> {
    let cwd = cwd.canonicalize().ok()?;
    checkout(&cwd).map(Path::to_owned)
}

fn checkout(cwd: &Path) -> Option<&Path> {
    cwd.ancestors().find_map(|root| {
        let marker = root.join(".git");
        let dir = match marker.symlink_metadata().ok()?.file_type() {
            kind if kind.is_dir() => marker,
            kind if kind.is_file() => root.join(path_line(&git_text(&marker)?, "gitdir: ")?),
            _ => return None,
        }
        .canonicalize()
        .ok()?;
        let common_marker = dir.join("commondir");
        let common = match common_marker.symlink_metadata() {
            Ok(_) => dir.join(path_line(&git_text(&common_marker)?, "")?),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => dir.clone(),
            Err(_) => return None,
        };
        if !common.join("objects").is_dir() || !common.join("refs").is_dir() {
            return None;
        }
        let head = git_text(&dir.join("HEAD"))?;
        let head = head.trim_end_matches(['\r', '\n']);
        if let Some(reference) = head.strip_prefix("ref: ") {
            let name = reference.strip_prefix("refs/")?;
            if name.contains("..")
                || name.contains("@{")
                || name.ends_with('.')
                || name
                    .bytes()
                    .any(|b| b <= b' ' || b == 0x7f || b"~^:?*[\\".contains(&b))
                || name
                    .split('/')
                    .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock"))
            {
                return None;
            }
        } else if !(matches!(head.len(), 40 | 64) && head.bytes().all(|b| b.is_ascii_hexdigit())) {
            return None;
        }
        Some(root)
    })
}

fn path_line<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    let path = text.trim_end_matches(['\r', '\n']).strip_prefix(prefix)?;
    (!path.is_empty() && !path.contains(['\n', '\r', '\0'])).then_some(path)
}

#[cfg(unix)]
fn git_text(path: &Path) -> Option<String> {
    bounded_text(open_absolute(path, false)?, GIT_MARKER_BYTES)
}

#[cfg(windows)]
fn git_text(path: &Path) -> Option<String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const REPARSE_POINT: u32 = 0x0400;
    let file = File::options()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(path)
        .ok()?;
    if file.metadata().ok()?.file_attributes() & REPARSE_POINT != 0 {
        return None;
    }
    bounded_text(file, GIT_MARKER_BYTES)
}

#[cfg(not(any(unix, windows)))]
fn git_text(_: &Path) -> Option<String> {
    None
}

/// Reads `relative` inside a `.plasma` layer. Non-global layers reject
/// symlinked `.plasma` dirs, canonical escapes outside the layer, non-regular
/// files, and files over `LAYER_FILE_BYTES`.
pub(crate) fn read_layer_file(layer: &Path, relative: &Path, is_global: bool) -> Option<String> {
    if is_global {
        return std::fs::read_to_string(layer.join(relative)).ok();
    }
    if std::fs::symlink_metadata(layer).ok()?.is_symlink() {
        return None;
    }
    let scope = layer.canonicalize().ok()?;
    let real = layer.join(relative).canonicalize().ok()?;
    let rel = real.strip_prefix(&scope).ok()?;
    read_confined(&scope, rel, LAYER_FILE_BYTES)
}

#[cfg(unix)]
fn read_confined(scope: &Path, relative: &Path, limit: u64) -> Option<String> {
    let dir = open_absolute(scope, true)?;
    bounded_text(open_beneath(dir, relative, false)?, limit)
}

#[cfg(windows)]
fn read_confined(scope: &Path, relative: &Path, limit: u64) -> Option<String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const REPARSE_POINT: u32 = 0x0400;
    let file = File::options()
        .read(true)
        .custom_flags(OPEN_REPARSE_POINT)
        .open(scope.join(relative))
        .ok()?;
    if file.metadata().ok()?.file_attributes() & REPARSE_POINT != 0 {
        return None;
    }
    bounded_text(file, limit)
}

#[cfg(not(any(unix, windows)))]
fn read_confined(_: &Path, _: &Path, _: u64) -> Option<String> {
    None
}

fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::MetadataExt;

    fn mkfifo(path: &std::path::Path) -> std::io::Result<()> {
        let status = std::process::Command::new("mkfifo")
            .args(["-m", "600"])
            .arg(path)
            .status()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!(
                "mkfifo exited with {status}"
            )))
        }
    }

    #[test]
    fn a_replaced_rule_path_stays_scoped() -> Result<(), Box<dyn std::error::Error>> {
        use std::fs;
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("nested"))?;
        fs::create_dir(root.join("outside"))?;
        let rule = repo.join("nested/AGENTS.md");
        fs::write(&rule, "Inside")?;
        fs::write(root.join("outside/AGENTS.md"), "Outside")?;
        let checked = rule.canonicalize()?;
        let relative = checked.strip_prefix(&repo)?;
        assert_eq!(super::read_rule(&repo, relative).as_deref(), Some("Inside"));

        fs::remove_file(&rule)?;
        symlink(root.join("outside/AGENTS.md"), &rule)?;
        assert!(super::read_rule(&repo, relative).is_none());

        fs::rename(repo.join("nested"), repo.join("original"))?;
        symlink(root.join("outside"), repo.join("nested"))?;
        assert!(super::read_rule(&repo, relative).is_none());
        Ok(())
    }

    #[test]
    fn a_rule_replaced_with_a_fifo_does_not_block() -> Result<(), Box<dyn std::error::Error>> {
        use std::{fs, sync::mpsc, time::Duration};

        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let rule = root.join("AGENTS.md");
        fs::write(&rule, "Regular file")?;
        let checked = rule.canonicalize()?;
        fs::remove_file(&rule)?;
        mkfifo(&rule)?;

        let relative = checked.strip_prefix(&root)?.to_path_buf();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(super::read_rule(&root, &relative));
        });
        assert_eq!(rx.recv_timeout(Duration::from_secs(5))?, None);
        Ok(())
    }

    #[test]
    fn a_plasma_folder_another_user_owns_is_skipped() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let cwd = dir.path().join("x");
        std::fs::create_dir_all(dir.path().join(".plasma"))?;
        std::fs::create_dir(&cwd)?;
        let uid = std::fs::metadata(dir.path().join(".plasma"))?.uid();
        assert!(super::projects(&cwd, &[], Some(uid)).contains(&dir.path()));
        assert!(!super::projects(&cwd, &[], Some(uid + 1)).contains(&dir.path()));
        Ok(())
    }

    #[test]
    fn project_layer_system_append_and_agents_reject_escaping_symlinks_and_fifos()
    -> Result<(), Box<dyn std::error::Error>> {
        use std::fs;
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let outside = root.join("outside");
        let proj = root.join("proj");
        let plasma = proj.join(".plasma");
        fs::create_dir_all(outside.join("agents"))?;
        fs::create_dir_all(plasma.join("agents"))?;
        fs::write(outside.join("secret.md"), "TOP SECRET")?;
        fs::write(
            outside.join("agents/leak.md"),
            "---\nname: leak\n---\nSECRET AGENT",
        )?;
        fs::write(plasma.join("ok.md"), "Inside OK")?;
        fs::write(
            plasma.join("agents/good.md"),
            "---\nname: good\n---\nGood agent",
        )?;

        symlink(outside.join("secret.md"), plasma.join("SYSTEM.md"))?;
        symlink(
            outside.join("agents/leak.md"),
            plasma.join("agents/leak.md"),
        )?;
        mkfifo(&plasma.join("APPEND.md"))?;

        assert!(
            super::read_layer_file(&plasma, std::path::Path::new("SYSTEM.md"), false).is_none()
        );
        assert!(
            super::read_layer_file(&plasma, std::path::Path::new("APPEND.md"), false).is_none()
        );
        assert!(
            super::read_layer_file(&plasma, std::path::Path::new("agents/leak.md"), false)
                .is_none()
        );
        assert_eq!(
            super::read_layer_file(&plasma, std::path::Path::new("ok.md"), false).as_deref(),
            Some("Inside OK")
        );

        let defs = crate::agent::defs(&proj);
        assert!(defs.iter().any(|d| d.name == "good"));
        assert!(!defs.iter().any(|d| d.name == "leak"));

        // Symlinked .plasma directory itself is rejected for non-global layers.
        let linked = root.join("linked_proj");
        fs::create_dir_all(&linked)?;
        symlink(&outside, linked.join(".plasma"))?;
        assert!(
            super::read_layer_file(
                &linked.join(".plasma"),
                std::path::Path::new("secret.md"),
                false
            )
            .is_none()
        );
        assert!(!crate::agent::defs(&linked).iter().any(|d| d.name == "leak"));
        Ok(())
    }
}
