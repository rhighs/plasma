use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const BUDGET: usize = 1_300;

const BASE: &str = "\
You are Plasma, a coding agent working in the user's terminal. Complete the user's request with the tools available, then stop.

# Tools
- Make independent tool calls in parallel.
- A denied tool call is final for that call; adjust instead of retrying it.

# Changes
- For implementation requests, search until you can name the next edit, then make it. Search again only to answer a specific question.
- Make the smallest change that does the job and match the surrounding code's style.
- Do not add comments, abstractions or features nobody asked for.
- Run the project's own checks for what you changed and report failures honestly.
- Treat unfamiliar files and changes as the user's work: never delete, revert or overwrite them without asking.
- Do not run destructive commands (reset --hard, force push, recursive delete) unless the user asked for that exact operation.
- Never commit or push unless asked.

# Output
- Lead with the result; no preamble.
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
    pub wording: crate::wording::Wording,
}

impl Env {
    /// The innermost `SYSTEM.md` wins; `APPEND.md` from every layer follows
    /// the project's `AGENTS.md`, outermost first.
    pub fn detect(cwd: &Path) -> Result<Self, String> {
        let root = root(cwd);
        let layers = layers(cwd);
        let agents = read(root.join("AGENTS.md"));
        let wording = crate::wording::Wording::load(&layers)?;
        Ok(Self {
            cwd: cwd.to_owned(),
            platform: std::env::consts::OS.to_owned(),
            date: today(),
            git: root.join(".git").exists(),
            base: layers.iter().rev().find_map(|l| read(l.join("SYSTEM.md"))),
            instructions: agents
                .into_iter()
                .chain(layers.iter().filter_map(|l| read(l.join("APPEND.md"))))
                .collect(),
            wording,
        })
    }
}

/// `~/.plasma`, the layer that applies everywhere.
pub fn global() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".plasma"))
}

/// Project directories `plasma trust` listed, from `~/.plasma/trusted`.
pub fn trusted() -> Vec<PathBuf> {
    global()
        .and_then(|g| std::fs::read_to_string(g.join("trusted")).ok())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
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
    let home = std::env::var_os("HOME")?;
    std::fs::metadata(home).ok().map(|m| m.uid())
}

#[cfg(not(unix))]
fn owner() -> Option<u32> {
    None
}

/// `$HOME` as set and as resolved, since a working directory reached through a
/// symlinked home (macOS `/var` -> `/private/var`) never equals the unresolved one.
fn homes() -> Vec<PathBuf> {
    let Some(h) = std::env::var_os("HOME").map(PathBuf::from) else {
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

/// The date goes last: it is the only part that changes from day to day, so
/// everything before it stays a byte-stable, cacheable prefix.
pub fn build(env: &Env) -> String {
    let mut s = format!(
        "{}\n\n{}\n\n<env>\ncwd: {}\nplatform: {}\ngit: {}\n</env>",
        env.base.as_ref().map_or(BASE, |(_, t)| t.trim_end()),
        env.wording.instructions(),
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
    let home = std::env::var_os("HOME").map(PathBuf::from);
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

/// Where a session works, as ACLP servers see it on every prompt: the
/// directory, its git root, repo name and branch, and the date. The git facts
/// are absent outside a repository or on a detached head.
pub fn place(cwd: &Path) -> serde_json::Value {
    let mut v = serde_json::json!({ "cwd": cwd, "date": today() });
    let Some(root) = cwd.ancestors().find(|d| d.join(".git").exists()) else {
        return v;
    };
    v["root"] = serde_json::json!(root);
    if let Some(name) = root.file_name() {
        v["repo"] = serde_json::json!(name.to_string_lossy());
    }
    if let Some(b) = branch(&root.join(".git")) {
        v["branch"] = serde_json::json!(b);
    }
    v
}

/// The checked-out branch from `HEAD`, following a worktree's `gitdir:` file.
fn branch(git: &Path) -> Option<String> {
    let dir = if git.is_file() {
        let to = std::fs::read_to_string(git).ok()?;
        git.parent()?.join(to.strip_prefix("gitdir:")?.trim())
    } else {
        git.to_owned()
    };
    let head = std::fs::read_to_string(dir.join("HEAD")).ok()?;
    Some(head.strip_prefix("ref: refs/heads/")?.trim().to_owned())
}

fn read(p: PathBuf) -> Option<(PathBuf, String)> {
    let text = std::fs::read_to_string(&p).ok()?;
    (!text.trim().is_empty()).then_some((p, text))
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
}
