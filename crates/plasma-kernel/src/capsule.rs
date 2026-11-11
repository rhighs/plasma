//! Capsules: skills plasma keeps its own copy of, imported from another
//! harness, a directory, a git repository or an https tarball.
//!
//! A capsule is `<scope>/capsules/<name>/capsule.toml` plus
//! `skills/<skill>/SKILL.md` and the files each skill ships (`cells/` is
//! reserved). The global scope is `~/.plasma/capsules`; a project's is
//! `<root>/.plasma/capsules`, read only when the project is trusted. The
//! digest covers `skills/` and is checked against the bytes the skills are
//! parsed from. A project capsule's expected digest lives outside the repo,
//! in `~/.plasma/pins.toml`, so a commit cannot approve its own change.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::prompt;
use crate::skill::{self, Skill};

pub const MAX_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_FILES: usize = 10_000;
pub const MAX_DEPTH: usize = 12;

/// Harness ids `sources` and `import` know, with their labels.
pub const HARNESSES: [(&str, &str); 5] = [
    ("agents", "Agents"),
    ("claude-code", "Claude Code"),
    ("codex", "Codex"),
    ("opencode", "opencode"),
    ("pi", "Pi"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Scope {
    Global,
    Project,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Harness,
    Path,
    Git,
    Url,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The git commit last fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// The tarball's expected sha256, when the user pinned one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default = "yes")]
    pub enabled: bool,
    pub digest: String,
    pub source: Origin,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Serialize)]
pub struct Capsule {
    pub name: String,
    pub scope: Scope,
    pub dir: PathBuf,
    /// `None` when `capsule.toml` cannot be read.
    pub manifest: Option<Manifest>,
    pub skills: Vec<String>,
    /// Why its skills do not load, when they do not.
    pub problem: Option<String>,
}

impl Capsule {
    pub fn enabled(&self) -> bool {
        self.manifest.as_ref().is_some_and(|m| m.enabled)
    }
}

/// A harness whose skills can be imported into one capsule named `id`.
#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub id: String,
    pub label: String,
    pub scope: Scope,
    /// The source directories, symlinks resolved.
    pub dirs: Vec<PathBuf>,
    pub count: usize,
    pub imported: bool,
    pub enabled: bool,
}

/// What an import or update changed, by skill name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Diff {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub changed: Vec<String>,
    /// New `` !`cmd` `` lines in added or changed skills, as `skill: line`.
    pub commands: Vec<String>,
    pub rev: Option<String>,
}

/// `^[a-z0-9][a-z0-9-]{0,63}$`.
pub fn valid(name: &str) -> bool {
    name.len() <= 64
        && name
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

struct Env {
    home: PathBuf,
    /// `~/.plasma`.
    plasma: PathBuf,
    config: PathBuf,
    /// The project root, when it is trusted and its `.plasma` is ours.
    root: Option<PathBuf>,
}

fn env(cwd: &Path) -> Result<Env, String> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("set HOME")?;
    let plasma = prompt::global().ok_or("set HOME")?;
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map_or_else(|| home.join(".config"), PathBuf::from);
    let root = prompt::root(cwd);
    let dot = root.join(".plasma");
    let ok = root != home
        && prompt::trusted().contains(&root)
        && (!dot.exists() || prompt::layers(cwd).contains(&dot));
    Ok(Env {
        home,
        plasma,
        config,
        root: ok.then_some(root),
    })
}

impl Env {
    fn dir(&self, s: Scope) -> Result<PathBuf, String> {
        match s {
            Scope::Global => Ok(self.plasma.join("capsules")),
            Scope::Project => self
                .root
                .as_ref()
                .map(|r| r.join(".plasma").join("capsules"))
                .ok_or_else(|| "this project is not trusted; run plasma trust".to_owned()),
        }
    }

    fn pins(&self) -> PathBuf {
        self.plasma.join("pins.toml")
    }

    /// Where a top-level skill may resolve to: anywhere for the user's own
    /// harness folders, inside the project for a project's.
    fn bound(&self, s: Scope) -> Option<PathBuf> {
        match s {
            Scope::Global => None,
            Scope::Project => self.root.as_ref().and_then(|r| r.canonicalize().ok()),
        }
    }

    fn locate(&self, name: &str) -> Result<(Scope, PathBuf), String> {
        if !valid(name) {
            return Err(format!("`{name}` is not a capsule name"));
        }
        [Scope::Project, Scope::Global]
            .into_iter()
            .filter_map(|s| self.dir(s).ok().map(|d| (s, d.join(name))))
            .find(|(_, d)| d.join("capsule.toml").is_file())
            .ok_or_else(|| format!("no capsule named `{name}`; see plasma capsule list"))
    }
}

type Tree = BTreeMap<String, Vec<u8>>;

/// Regular files under `dir` by `/`-joined relative path. Symlinks are never
/// followed, so what is hashed is exactly what is parsed.
fn read_tree(dir: &Path) -> Result<Tree, String> {
    let mut out = Tree::new();
    let mut total = 0;
    walk(dir, "", 0, &mut out, &mut total)?;
    Ok(out)
}

fn walk(
    dir: &Path,
    rel: &str,
    depth: usize,
    out: &mut Tree,
    total: &mut u64,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "{} is nested deeper than {MAX_DEPTH}",
            dir.display()
        ));
    }
    let rd = std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for e in rd.flatten() {
        let Some(n) = e.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let p = e.path();
        let r = if rel.is_empty() {
            n
        } else {
            format!("{rel}/{n}")
        };
        let Ok(m) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        if m.is_dir() {
            walk(&p, &r, depth + 1, out, total)?;
        } else if m.is_file() {
            let buf = std::fs::read(&p).map_err(|e| format!("{}: {e}", p.display()))?;
            *total += buf.len() as u64;
            if *total > MAX_BYTES || out.len() >= MAX_FILES {
                return Err(format!(
                    "{} holds more than {MAX_FILES} files or {MAX_BYTES} bytes",
                    dir.display()
                ));
            }
            out.insert(r, buf);
        }
    }
    Ok(())
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `sha256:` over each file in path order: type, path, length, contents.
fn digest(tree: &Tree) -> String {
    let mut h = Sha256::new();
    for (p, b) in tree {
        h.update(b"f");
        h.update(p.as_bytes());
        h.update([0]);
        h.update((b.len() as u64).to_le_bytes());
        h.update(b);
    }
    format!("sha256:{}", hex(&h.finalize()))
}

/// The skills a verified tree holds, one per `<skill>/SKILL.md`.
fn parse_tree(tree: &Tree, skills: &Path) -> Vec<Skill> {
    let mut out: Vec<Skill> = tree
        .iter()
        .filter_map(|(p, b)| {
            let (dir, file) = p.split_once('/')?;
            if file != "SKILL.md" {
                return None;
            }
            skill::parse(std::str::from_utf8(b).ok()?, &skills.join(dir), dir)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    out
}

fn read_manifest(dir: &Path) -> Result<Manifest, String> {
    let f = dir.join("capsule.toml");
    let text = std::fs::read_to_string(&f).map_err(|e| format!("{}: {e}", f.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", f.display()))
}

fn write_atomic(file: &Path, text: &str) -> Result<(), String> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let tmp = file.with_extension(format!("tmp-{}", std::process::id()));
    std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, file).map_err(|e| format!("{}: {e}", file.display()))
}

fn write_manifest(dir: &Path, m: &Manifest) -> Result<(), String> {
    let text = toml::to_string(m).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("capsule.toml"), &text)
}

fn read_pins(env: &Env) -> BTreeMap<String, String> {
    std::fs::read_to_string(env.pins())
        .ok()
        .and_then(|t| toml::from_str(&t).ok())
        .unwrap_or_default()
}

fn pin(env: &Env, dir: &Path, digest: Option<&str>) -> Result<(), String> {
    let mut pins = read_pins(env);
    let key = dir.to_string_lossy().into_owned();
    match digest {
        Some(d) => pins.insert(key, d.to_owned()),
        None => pins.remove(&key),
    };
    let text = toml::to_string(&pins).map_err(|e| e.to_string())?;
    write_atomic(&env.pins(), &text)
}

/// Every capsule of both scopes, global first, each verified and parsed in
/// one read.
fn scan(env: &Env) -> Vec<(Capsule, Vec<Skill>)> {
    let pins = read_pins(env);
    let mut out = Vec::new();
    for scope in [Scope::Global, Scope::Project] {
        let Ok(base) = env.dir(scope) else {
            continue;
        };
        let Ok(rd) = std::fs::read_dir(&base) else {
            continue;
        };
        let mut names: Vec<String> = rd
            .flatten()
            .filter_map(|e| e.file_name().to_str().map(str::to_owned))
            .filter(|n| valid(n))
            .collect();
        names.sort();
        for name in names {
            let dir = base.join(&name);
            out.push(load_one(&pins, scope, name, dir));
        }
    }
    out
}

fn load_one(
    pins: &BTreeMap<String, String>,
    scope: Scope,
    name: String,
    dir: PathBuf,
) -> (Capsule, Vec<Skill>) {
    let mut c = Capsule {
        name,
        scope,
        manifest: None,
        skills: Vec::new(),
        problem: None,
        dir,
    };
    let m = match read_manifest(&c.dir) {
        Ok(m) => m,
        Err(e) => {
            c.problem = Some(e);
            return (c, Vec::new());
        }
    };
    let skills_dir = c.dir.join("skills");
    let tree = match read_tree(&skills_dir) {
        Ok(t) => t,
        Err(e) => {
            c.manifest = Some(m);
            c.problem = Some(e);
            return (c, Vec::new());
        }
    };
    let d = digest(&tree);
    let approve = format!("run plasma capsule approve {}", c.name);
    c.problem = match scope {
        Scope::Global if d != m.digest => {
            Some(format!("its files changed since import; {approve}"))
        }
        Scope::Project => match pins.get(c.dir.to_string_lossy().as_ref()) {
            None => Some(format!("not approved on this machine; {approve}")),
            Some(p) if *p != d => Some(format!("its files changed since approval; {approve}")),
            Some(_) => None,
        },
        Scope::Global => None,
    };
    let skills = parse_tree(&tree, &skills_dir);
    c.skills = skills.iter().map(|s| s.name.clone()).collect();
    c.manifest = Some(m);
    if c.problem.is_some() {
        return (c, Vec::new());
    }
    (c, skills)
}

/// Every capsule, its state and skill names.
pub fn list(cwd: &Path) -> Result<Vec<Capsule>, String> {
    Ok(scan(&env(cwd)?).into_iter().map(|(c, _)| c).collect())
}

/// The skills of every enabled, verified capsule, and a warning for each one
/// skipped. Global capsules come first; a project capsule never replaces a
/// skill already loaded or a `reserved` (built-in) name.
pub fn skills(cwd: &Path, reserved: &[&str]) -> (Vec<Skill>, Vec<String>) {
    match env(cwd) {
        Ok(e) => resolve(scan(&e), reserved),
        Err(e) => (Vec::new(), vec![e]),
    }
}

fn resolve(all: Vec<(Capsule, Vec<Skill>)>, reserved: &[&str]) -> (Vec<Skill>, Vec<String>) {
    let mut out: Vec<Skill> = Vec::new();
    let mut warn = Vec::new();
    for (c, skills) in all {
        if !c.enabled() && c.manifest.is_some() {
            continue;
        }
        if let Some(p) = &c.problem {
            warn.push(format!("capsule {}: {p}", c.name));
            continue;
        }
        for s in skills {
            if c.scope == Scope::Project && reserved.contains(&s.name.as_str()) {
                warn.push(format!(
                    "capsule {}: `{}` is a built-in name; skipped",
                    c.name, s.name
                ));
            } else if out.iter().any(|o| o.name == s.name) {
                warn.push(format!(
                    "capsule {}: `{}` is already defined; kept the first",
                    c.name, s.name
                ));
            } else {
                out.push(s);
            }
        }
    }
    (out, warn)
}

fn plugins(file: &Path) -> Vec<PathBuf> {
    let Some(v) = std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
    else {
        return Vec::new();
    };
    let Some(all) = v.get("plugins").and_then(serde_json::Value::as_object) else {
        return Vec::new();
    };
    all.values()
        .flat_map(|x| match x {
            serde_json::Value::Array(a) => a.clone(),
            o => vec![o.clone()],
        })
        .filter_map(|x| x.get("installPath")?.as_str().map(PathBuf::from))
        .collect()
}

fn harness_dirs(env: &Env, id: &str, scope: Scope) -> Vec<PathBuf> {
    let rel = |base: &Path, ds: &[&str]| ds.iter().map(|d| base.join(d)).collect::<Vec<_>>();
    let raw = match (scope, &env.root) {
        (Scope::Global, _) => {
            let h = &env.home;
            match id {
                "agents" => rel(h, &[".agents/skills"]),
                "claude-code" => {
                    let mut v = rel(h, &[".claude/skills", ".claude/commands"]);
                    for p in plugins(&h.join(".claude/plugins/installed_plugins.json")) {
                        v.extend(rel(&p, &["skills", "commands"]));
                    }
                    v
                }
                "codex" => rel(h, &[".codex/skills", ".codex/prompts"]),
                "opencode" => rel(
                    &env.config.join("opencode"),
                    &["skills", "skill", "commands", "command"],
                ),
                "pi" => rel(h, &[".pi/agent/skills", ".pi/agent/prompts"]),
                _ => Vec::new(),
            }
        }
        (Scope::Project, Some(r)) => match id {
            "agents" => rel(r, &[".agents/skills"]),
            "claude-code" => rel(r, &[".claude/skills", ".claude/commands"]),
            "codex" => rel(r, &[".codex/skills", ".codex/prompts"]),
            "opencode" => rel(r, &[".opencode/skills", ".opencode/commands"]),
            "pi" => rel(r, &[".pi/skills", ".pi/prompts"]),
            _ => Vec::new(),
        },
        (Scope::Project, None) => Vec::new(),
    };
    let bound = env.bound(scope);
    let mut out: Vec<PathBuf> = Vec::new();
    for d in raw {
        if let Ok(real) = d.canonicalize()
            && real.is_dir()
            && bound.as_ref().is_none_or(|b| real.starts_with(b))
            && !out.contains(&real)
        {
            out.push(real);
        }
    }
    out
}

/// The skills in `dirs` as `(name, path)`: each folder with a `SKILL.md`,
/// then each `*.md` command file; the first of a name wins.
fn entries(dirs: &[PathBuf]) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else {
            continue;
        };
        let mut ps: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        ps.sort();
        for p in ps {
            let Some(n) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if n.starts_with('.') {
                continue;
            }
            let name = if p.join("SKILL.md").is_file() {
                n.to_lowercase()
            } else if p.is_file() && p.extension().is_some_and(|x| x == "md") {
                p.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
                    .to_lowercase()
            } else {
                continue;
            };
            if skill::valid_name(&name) && !out.iter().any(|(o, _)| *o == name) {
                out.push((name, p));
            }
        }
    }
    out
}

/// How a fetched or given directory lays out its skills: one skill, a
/// `skills/` (or `commands/`, `prompts/`) folder, or skills at the top.
fn layout(root: &Path, name: &str) -> Vec<(String, PathBuf)> {
    if root.join("SKILL.md").is_file() {
        return vec![(name.to_owned(), root.to_owned())];
    }
    let dirs: Vec<PathBuf> = ["skills", "commands", "prompts"]
        .iter()
        .map(|d| root.join(d))
        .filter(|d| d.is_dir())
        .collect();
    if dirs.is_empty() {
        entries(&[root.to_owned()])
    } else {
        entries(&dirs)
    }
}

#[derive(Default)]
struct Budget {
    bytes: u64,
    files: usize,
}

impl Budget {
    fn take(&mut self, len: u64) -> Result<(), String> {
        self.bytes += len;
        self.files += 1;
        if self.bytes > MAX_BYTES || self.files > MAX_FILES {
            return Err(format!(
                "the source holds more than {MAX_FILES} files or {MAX_BYTES} bytes"
            ));
        }
        Ok(())
    }
}

/// Copies each skill into `dst/<name>`: a folder as is, a command file as
/// `SKILL.md`. A top-level entry resolving outside `bound` is skipped.
fn stage(list: &[(String, PathBuf)], dst: &Path, bound: Option<&Path>) -> Result<(), String> {
    let mut budget = Budget::default();
    for (name, p) in list {
        let to = dst.join(name);
        let Ok(real) = p.canonicalize() else {
            continue;
        };
        if to.exists() || bound.is_some_and(|b| !real.starts_with(b)) {
            continue;
        }
        if real.is_dir() {
            copy_tree(&real, &to, &real, 0, &mut budget)?;
        } else {
            std::fs::create_dir_all(&to).map_err(|e| format!("{}: {e}", to.display()))?;
            copy_file(&real, &to.join("SKILL.md"), &mut budget)?;
        }
    }
    Ok(())
}

/// Regular files only; a symlink is copied as its target when that stays
/// inside `root`, else skipped. `.git` is never copied.
fn copy_tree(
    src: &Path,
    dst: &Path,
    root: &Path,
    depth: usize,
    b: &mut Budget,
) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err(format!(
            "{} is nested deeper than {MAX_DEPTH}",
            src.display()
        ));
    }
    std::fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    let rd = std::fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))?;
    for e in rd.flatten() {
        let n = e.file_name();
        if n == ".git" {
            continue;
        }
        let p = e.path();
        let Ok(m) = std::fs::symlink_metadata(&p) else {
            continue;
        };
        let real = if m.file_type().is_symlink() {
            match p.canonicalize() {
                Ok(r) if r.starts_with(root) => r,
                _ => continue,
            }
        } else {
            p
        };
        let Ok(m) = std::fs::metadata(&real) else {
            continue;
        };
        if m.is_dir() {
            copy_tree(&real, &dst.join(&n), root, depth + 1, b)?;
        } else if m.is_file() {
            copy_file(&real, &dst.join(&n), b)?;
        }
    }
    Ok(())
}

fn copy_file(src: &Path, dst: &Path, b: &mut Budget) -> Result<(), String> {
    let len = std::fs::metadata(src)
        .map_err(|e| format!("{}: {e}", src.display()))?
        .len();
    b.take(len)?;
    std::fs::copy(src, dst).map_err(|e| format!("{}: {e}", src.display()))?;
    Ok(())
}

/// A directory removed when dropped.
struct Tmp(PathBuf);

impl Tmp {
    fn new(base: &Path, tag: &str) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        let p = base.join(format!(".{tag}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&p).map_err(|e| format!("{}: {e}", p.display()))?;
        Ok(Self(p))
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Builds the capsule in a temporary directory, then swaps it in; the
/// previous copy's `enabled` and `version` carry over. A project capsule is
/// re-pinned to what was just written.
fn install(
    env: &Env,
    scope: Scope,
    name: &str,
    source: Origin,
    fill: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<Diff, String> {
    if !valid(name) {
        return Err(format!("`{name}` is not a capsule name"));
    }
    let base = env.dir(scope)?;
    let tmp = Tmp::new(&base, &format!("new-{name}"))?;
    let skills = tmp.0.join("skills");
    std::fs::create_dir_all(&skills).map_err(|e| format!("{}: {e}", skills.display()))?;
    fill(&skills)?;
    let tree = read_tree(&skills)?;
    if tree.is_empty() {
        return Err("found no skills to import".into());
    }
    let dst = base.join(name);
    let old = read_manifest(&dst).ok();
    let before = read_tree(&dst.join("skills")).unwrap_or_default();
    let m = Manifest {
        name: name.to_owned(),
        version: old.as_ref().and_then(|o| o.version.clone()),
        enabled: old.as_ref().is_none_or(|o| o.enabled),
        digest: digest(&tree),
        source,
    };
    write_manifest(&tmp.0, &m)?;
    let trash = Tmp::new(&base, &format!("old-{name}"))?;
    if dst.exists() {
        std::fs::rename(&dst, trash.0.join(name)).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    std::fs::rename(&tmp.0, &dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    if scope == Scope::Project {
        pin(env, &dst, Some(&m.digest))?;
    }
    let mut d = diff(&before, &tree);
    d.rev = m.source.rev;
    Ok(d)
}

fn diff(old: &Tree, new: &Tree) -> Diff {
    let group = |t: &Tree| {
        let mut g: BTreeMap<String, Vec<(String, Vec<u8>)>> = BTreeMap::new();
        for (p, b) in t {
            if let Some((s, rest)) = p.split_once('/') {
                g.entry(s.to_owned())
                    .or_default()
                    .push((rest.to_owned(), b.clone()));
            }
        }
        g
    };
    let (o, n) = (group(old), group(new));
    let lines = |t: &Tree, s: &str| -> Vec<String> {
        t.get(&format!("{s}/SKILL.md"))
            .map(|b| {
                String::from_utf8_lossy(b)
                    .lines()
                    .filter(|l| l.contains("!`"))
                    .map(|l| l.trim().to_owned())
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut d = Diff::default();
    for (s, files) in &n {
        match o.get(s) {
            None => d.added.push(s.clone()),
            Some(f) if f != files => d.changed.push(s.clone()),
            Some(_) => continue,
        }
        let was = lines(old, s);
        d.commands.extend(
            lines(new, s)
                .into_iter()
                .filter(|l| !was.contains(l))
                .map(|l| format!("{s}: {l}")),
        );
    }
    d.removed = o.keys().filter(|s| !n.contains_key(*s)).cloned().collect();
    d
}

/// The harness sources of both scopes; a project's only when it is trusted.
pub fn sources(cwd: &Path) -> Result<Vec<Source>, String> {
    let env = env(cwd)?;
    let have = scan(&env);
    let mut out = Vec::new();
    for scope in [Scope::Global, Scope::Project] {
        for (id, label) in HARNESSES {
            let dirs = harness_dirs(&env, id, scope);
            if dirs.is_empty() {
                continue;
            }
            let cap = have.iter().find(|(c, _)| c.scope == scope && c.name == id);
            out.push(Source {
                id: id.to_owned(),
                label: label.to_owned(),
                scope,
                count: entries(&dirs).len(),
                dirs,
                imported: cap.is_some(),
                enabled: cap.is_some_and(|(c, _)| c.enabled()),
            });
        }
    }
    Ok(out)
}

/// Copies harness `id`'s skills of `scope` into the capsule `id`.
pub fn import(cwd: &Path, id: &str, scope: Scope) -> Result<Diff, String> {
    import_in(&env(cwd)?, id, scope)
}

fn import_in(env: &Env, id: &str, scope: Scope) -> Result<Diff, String> {
    if !HARNESSES.iter().any(|(h, _)| *h == id) {
        let ids: Vec<&str> = HARNESSES.iter().map(|(h, _)| *h).collect();
        return Err(format!("no source `{id}`; one of {}", ids.join(", ")));
    }
    let dirs = harness_dirs(env, id, scope);
    if dirs.is_empty() {
        return Err(format!("{id} has no skill folders here"));
    }
    let bound = env.bound(scope);
    let source = Origin {
        kind: Kind::Harness,
        harness: Some(id.to_owned()),
        path: None,
        url: None,
        rev: None,
        sha256: None,
    };
    install(env, scope, id, source, |dst| {
        stage(&entries(&dirs), dst, bound.as_deref())
    })
}

/// Adds a capsule from a directory, a git URL (`https://`, `ssh://`, `git@`)
/// or an https tarball (`.tar.gz`, `.tgz`, `.tar`, optionally ending in
/// `#sha256=<hex>`), named after its last path segment.
pub fn add(cwd: &Path, src: &str, scope: Scope) -> Result<(String, Diff), String> {
    let env = env(cwd)?;
    let source = origin(src, cwd)?;
    let name = name_of(&source).ok_or_else(|| format!("cannot name a capsule after {src}"))?;
    if env.dir(scope)?.join(&name).exists() {
        return Err(format!("capsule `{name}` exists; update or remove it"));
    }
    fetch(&env, scope, &name, source).map(|d| (name, d))
}

fn origin(src: &str, cwd: &Path) -> Result<Origin, String> {
    let mut o = Origin {
        kind: Kind::Path,
        harness: None,
        path: None,
        url: None,
        rev: None,
        sha256: None,
    };
    let (url, sha) = match src.split_once("#sha256=") {
        Some((u, h)) => (u, Some(h.to_ascii_lowercase())),
        None => (src, None),
    };
    if tarball(url) && url.contains("://") {
        if !url.starts_with("https://") {
            return Err("a tarball is fetched over https only".into());
        }
        if let Some(h) = &sha
            && (h.len() != 64 || !h.chars().all(|c| c.is_ascii_hexdigit()))
        {
            return Err("#sha256= takes 64 hex digits".into());
        }
        o.kind = Kind::Url;
        o.url = Some(url.to_owned());
        o.sha256 = sha;
        return Ok(o);
    }
    if src.contains("://") || src.starts_with("git@") || src.starts_with('-') {
        git_url(src)?;
        o.kind = Kind::Git;
        o.url = Some(src.to_owned());
        return Ok(o);
    }
    let p = cwd
        .join(src)
        .canonicalize()
        .map_err(|e| format!("{src}: {e}"))?;
    if !p.is_dir() {
        return Err(format!("{src} is not a directory"));
    }
    o.path = Some(p);
    Ok(o)
}

fn tarball(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or_default();
    [".tar.gz", ".tgz", ".tar"]
        .iter()
        .any(|x| path.ends_with(x))
}

fn git_url(url: &str) -> Result<(), String> {
    if url.starts_with('-') || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(format!("`{url}` is not a git URL"));
    }
    if ["https://", "ssh://", "git@"]
        .iter()
        .any(|p| url.starts_with(p))
    {
        return Ok(());
    }
    Err(format!("`{url}` is not an https://, ssh:// or git@ URL"))
}

fn name_of(o: &Origin) -> Option<String> {
    let raw = match o.kind {
        Kind::Harness => o.harness.clone()?,
        Kind::Path => o.path.as_ref()?.file_name()?.to_str()?.to_owned(),
        Kind::Git | Kind::Url => {
            let u = o
                .url
                .as_deref()?
                .split(['?', '#'])
                .next()?
                .trim_end_matches('/');
            let last = u.rsplit(['/', ':']).next()?;
            [".tar.gz", ".tgz", ".tar", ".git"]
                .iter()
                .fold(last, |s, x| s.strip_suffix(x).unwrap_or(s))
                .to_owned()
        }
    };
    let slug: String = raw
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug: String = slug.trim_matches('-').chars().take(64).collect();
    valid(&slug).then_some(slug)
}

/// Fetches `source` again and installs it as `name`.
fn fetch(env: &Env, scope: Scope, name: &str, mut source: Origin) -> Result<Diff, String> {
    match source.kind {
        Kind::Harness => {
            let id = source.harness.clone().unwrap_or_default();
            import_in(env, &id, scope)
        }
        Kind::Path => {
            let p = source
                .path
                .clone()
                .ok_or("the capsule has no source path")?;
            let real = p
                .canonicalize()
                .map_err(|e| format!("{}: {e}", p.display()))?;
            install(env, scope, name, source, |dst| {
                stage(&layout(&real, name), dst, Some(&real))
            })
        }
        Kind::Git => {
            let url = source.url.clone().ok_or("the capsule has no source url")?;
            let base = env.dir(scope)?;
            let tmp = Tmp::new(&base, &format!("fetch-{name}"))?;
            let co = tmp.0.join("src");
            source.rev = Some(clone(&url, &co)?);
            let real = co
                .canonicalize()
                .map_err(|e| format!("{}: {e}", co.display()))?;
            install(env, scope, name, source, |dst| {
                stage(&layout(&real, name), dst, Some(&real))
            })
        }
        Kind::Url => {
            let url = source.url.clone().ok_or("the capsule has no source url")?;
            let base = env.dir(scope)?;
            let tmp = Tmp::new(&base, &format!("fetch-{name}"))?;
            let root = untar(&url, source.sha256.as_deref(), &tmp.0)?;
            install(env, scope, name, source, |dst| {
                stage(&layout(&root, name), dst, Some(&root))
            })
        }
    }
}

fn run(cmd: &mut Command) -> Result<Vec<u8>, String> {
    let out = cmd
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("cannot run {:?}: {e}", cmd.get_program()))?;
    if !out.status.success() {
        return Err(format!(
            "{:?} failed: {}",
            cmd.get_program(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(out.stdout)
}

/// A shallow clone of the default branch over https or ssh only, without
/// hooks, submodules or a prompt; the commit it checked out.
fn clone(url: &str, dst: &Path) -> Result<String, String> {
    git_url(url)?;
    run(Command::new("git")
        .args([
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "-c",
            "protocol.ssh.allow=always",
            "-c",
            "core.hooksPath=/dev/null",
            "clone",
            "--no-recurse-submodules",
            "--depth",
            "1",
            "--",
            url,
        ])
        .arg(dst)
        .env("GIT_TERMINAL_PROMPT", "0"))?;
    let rev = run(Command::new("git")
        .arg("-C")
        .arg(dst)
        .args(["rev-parse", "HEAD"]))?;
    Ok(String::from_utf8_lossy(&rev).trim().to_owned())
}

/// Checks `tar -tf` names against `tar -tvf` lines: relative paths without
/// `..`, regular files and directories only, at most `MAX_FILES`.
fn check_listing(names: &str, long: &str) -> Result<(), String> {
    let names: Vec<&str> = names.lines().collect();
    let kinds: Vec<&str> = long.lines().collect();
    if names.len() != kinds.len() {
        return Err("the archive listing is ambiguous".into());
    }
    if names.len() > MAX_FILES {
        return Err(format!("the archive holds more than {MAX_FILES} entries"));
    }
    for (n, l) in names.iter().zip(&kinds) {
        if !matches!(l.chars().next(), Some('-' | 'd')) {
            return Err(format!(
                "{n}: the archive may hold only files and directories"
            ));
        }
        let bad = n.starts_with('/')
            || Path::new(n)
                .components()
                .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir));
        if bad {
            return Err(format!("{n}: the archive path leaves its directory"));
        }
    }
    Ok(())
}

/// Downloads an https tarball into `dir`, checks its hash, listing and
/// unpacked size, then extracts it; the folder holding its contents.
fn untar(url: &str, sha: Option<&str>, dir: &Path) -> Result<PathBuf, String> {
    let file = dir.join("src.tar");
    run(Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "--proto-redir", "=https"])
        .args([
            "--max-filesize",
            &MAX_BYTES.to_string(),
            "--max-time",
            "300",
            "-o",
        ])
        .arg(&file)
        .arg(url))?;
    unpack(&file, sha, dir).map_err(|e| format!("{url}: {e}"))
}

fn unpack(file: &Path, sha: Option<&str>, dir: &Path) -> Result<PathBuf, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(format!("larger than {MAX_BYTES} bytes"));
    }
    if let Some(want) = sha {
        let got = hex(&Sha256::digest(&bytes));
        if got != want {
            return Err(format!("sha256 is {got}, expected {want}"));
        }
    }
    let names = run(Command::new("tar").arg("-tf").arg(file))?;
    let long = run(Command::new("tar").arg("-tvf").arg(file))?;
    check_listing(
        &String::from_utf8_lossy(&names),
        &String::from_utf8_lossy(&long),
    )?;
    unpacked_within(file)?;
    let out = dir.join("x");
    std::fs::create_dir_all(&out).map_err(|e| format!("{}: {e}", out.display()))?;
    run(Command::new("tar")
        .arg("-xf")
        .arg(file)
        .arg("-C")
        .arg(&out)
        .args(["--no-same-owner", "--no-same-permissions"]))?;
    let top: Vec<PathBuf> = std::fs::read_dir(&out)
        .map_err(|e| format!("{}: {e}", out.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    let root = match top.as_slice() {
        [one] if one.is_dir() => one.clone(),
        _ => out,
    };
    root.canonicalize()
        .map_err(|e| format!("{}: {e}", root.display()))
}

/// Streams every file's contents through `tar -xOf`, stopping past
/// `MAX_BYTES`, so a small archive cannot unpack into a full disk.
fn unpacked_within(file: &Path) -> Result<(), String> {
    let mut child = Command::new("tar")
        .arg("-xOf")
        .arg(file)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("cannot run tar: {e}"))?;
    let mut total = 0u64;
    let mut buf = vec![0u8; 64 * 1024];
    let mut over = false;
    if let Some(out) = child.stdout.as_mut() {
        loop {
            let n = out.read(&mut buf).map_err(|e| format!("tar: {e}"))?;
            if n == 0 {
                break;
            }
            total += n as u64;
            if total > MAX_BYTES {
                over = true;
                break;
            }
        }
    }
    if over {
        let _ = child.kill();
    }
    let _ = child.wait();
    if over {
        return Err(format!(
            "the archive unpacks to more than {MAX_BYTES} bytes"
        ));
    }
    Ok(())
}

/// One capsule's update: its name and what changed, or why it failed.
pub type Updated = (String, Result<Diff, String>);

/// Re-imports `name` (every capsule when `None`) from its source, each
/// result apart so one failure never stops the rest.
pub fn update(cwd: &Path, name: Option<&str>) -> Result<Vec<Updated>, String> {
    let env = env(cwd)?;
    let all: Vec<Capsule> = scan(&env).into_iter().map(|(c, _)| c).collect();
    let picked: Vec<Capsule> = match name {
        Some(n) => {
            let (scope, _) = env.locate(n)?;
            all.into_iter()
                .filter(|c| c.name == n && c.scope == scope)
                .collect()
        }
        None => all,
    };
    Ok(picked
        .into_iter()
        .map(|c| {
            let res = match c.manifest {
                Some(m) => fetch(&env, c.scope, &c.name, m.source),
                None => Err(c.problem.unwrap_or_default()),
            };
            (c.name, res)
        })
        .collect())
}

/// Turns a capsule on or off. Turning on a harness id with no capsule yet
/// imports it into the global scope; its diff is returned.
pub fn set_enabled(cwd: &Path, name: &str, on: bool) -> Result<Option<Diff>, String> {
    let env = env(cwd)?;
    let dir = match env.locate(name) {
        Ok((_, d)) => d,
        Err(_) if on && HARNESSES.iter().any(|(h, _)| *h == name) => {
            return import_in(&env, name, Scope::Global).map(Some);
        }
        Err(e) => return Err(e),
    };
    let mut m = read_manifest(&dir)?;
    m.enabled = on;
    write_manifest(&dir, &m)?;
    Ok(None)
}

/// Deletes a capsule and its pin; the directory it was in.
pub fn remove(cwd: &Path, name: &str) -> Result<PathBuf, String> {
    let env = env(cwd)?;
    let (scope, dir) = env.locate(name)?;
    let base = env.dir(scope)?;
    let trash = Tmp::new(&base, &format!("old-{name}"))?;
    std::fs::rename(&dir, trash.0.join(name)).map_err(|e| format!("{}: {e}", dir.display()))?;
    if scope == Scope::Project {
        pin(&env, &dir, None)?;
    }
    Ok(dir)
}

/// Accepts a capsule's current files: records their digest in
/// `capsule.toml` and, for a project capsule, pins it on this machine.
pub fn approve(cwd: &Path, name: &str) -> Result<String, String> {
    let env = env(cwd)?;
    let (scope, dir) = env.locate(name)?;
    let d = digest(&read_tree(&dir.join("skills"))?);
    let mut m = read_manifest(&dir)?;
    if m.digest != d {
        m.digest.clone_from(&d);
        write_manifest(&dir, &m)?;
    }
    if scope == Scope::Project {
        pin(&env, &dir, Some(&d))?;
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    type R = Result<(), Box<dyn std::error::Error>>;

    fn fixture(t: &Path) -> std::io::Result<Env> {
        let home = t.join("home");
        let root = t.join("proj");
        std::fs::create_dir_all(home.join(".plasma"))?;
        std::fs::create_dir_all(root.join(".plasma"))?;
        Ok(Env {
            plasma: home.join(".plasma"),
            config: home.join(".config"),
            home,
            root: Some(root),
        })
    }

    fn put(p: &Path, text: &str) -> std::io::Result<()> {
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(p, text)
    }

    fn skill_md(name: &str, body: &str) -> String {
        format!("---\nname: {name}\ndescription: d\n---\n{body}\n")
    }

    fn names(env: &Env, reserved: &[&str]) -> (Vec<String>, Vec<String>) {
        let (s, w) = resolve(scan(env), reserved);
        (s.into_iter().map(|s| s.name).collect(), w)
    }

    #[test]
    fn digest_is_stable_and_changes_on_edit() -> R {
        let t = tempfile::tempdir()?;
        put(&t.path().join("a/SKILL.md"), "one")?;
        put(&t.path().join("a/ref.md"), "two")?;
        let d1 = digest(&read_tree(t.path())?);
        assert_eq!(d1, digest(&read_tree(t.path())?));
        assert!(d1.starts_with("sha256:") && d1.len() == 71);
        put(&t.path().join("a/ref.md"), "twO")?;
        assert_ne!(d1, digest(&read_tree(t.path())?));
        Ok(())
    }

    #[test]
    fn import_turns_command_files_into_skills_and_a_mismatch_is_skipped() -> R {
        let t = tempfile::tempdir()?;
        let env = fixture(t.path())?;
        put(
            &env.home.join(".claude/skills/ship/SKILL.md"),
            &skill_md("ship", "Ship."),
        )?;
        put(
            &env.home.join(".claude/commands/Review.md"),
            "Review !`git diff`",
        )?;
        put(&env.home.join(".claude/commands/notes.txt"), "no")?;
        let d = import_in(&env, "claude-code", Scope::Global)?;
        assert_eq!(d.added, ["review", "ship"]);
        assert_eq!(d.commands, ["review: Review !`git diff`"]);
        let cap = env.plasma.join("capsules/claude-code");
        assert!(cap.join("skills/review/SKILL.md").is_file());
        assert_eq!(names(&env, &[]).0, ["review", "ship"]);

        put(
            &env.home.join(".claude/commands/Review.md"),
            "Review !`rm -rf /`",
        )?;
        let d = import_in(&env, "claude-code", Scope::Global)?;
        assert_eq!(
            (d.added.len(), d.changed.clone()),
            (0, vec!["review".to_owned()])
        );
        assert_eq!(d.commands, ["review: Review !`rm -rf /`"]);

        put(
            &cap.join("skills/ship/SKILL.md"),
            &skill_md("ship", "tampered"),
        )?;
        let (s, w) = names(&env, &[]);
        assert!(s.is_empty(), "{s:?}");
        assert!(w[0].contains("changed since import"), "{w:?}");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_leaving_the_skill_is_not_copied_and_a_capsule_symlink_is_not_read() -> R {
        let t = tempfile::tempdir()?;
        let env = fixture(t.path())?;
        put(&t.path().join("secret"), "key")?;
        let s = env.home.join(".agents/skills/s");
        put(&s.join("SKILL.md"), &skill_md("s", "x"))?;
        put(&s.join("in.md"), "inside")?;
        std::os::unix::fs::symlink(t.path().join("secret"), s.join("out"))?;
        std::os::unix::fs::symlink(s.join("in.md"), s.join("alias"))?;
        import_in(&env, "agents", Scope::Global)?;
        let cap = env.plasma.join("capsules/agents/skills/s");
        assert!(!cap.join("out").exists());
        assert_eq!(std::fs::read_to_string(cap.join("alias"))?, "inside");
        std::os::unix::fs::symlink(t.path().join("secret"), cap.join("planted"))?;
        assert_eq!(names(&env, &[]), (vec!["s".to_owned()], vec![]));
        Ok(())
    }

    #[test]
    fn a_project_capsule_needs_a_pin_and_never_overrides() -> R {
        let t = tempfile::tempdir()?;
        let env = fixture(t.path())?;
        let root = env.root.clone().ok_or("root")?;
        put(
            &env.home.join(".agents/skills/ship/SKILL.md"),
            &skill_md("ship", "global"),
        )?;
        import_in(&env, "agents", Scope::Global)?;
        put(
            &root.join(".claude/skills/ship/SKILL.md"),
            &skill_md("ship", "repo"),
        )?;
        put(
            &root.join(".claude/skills/help/SKILL.md"),
            &skill_md("help", "h"),
        )?;
        put(
            &root.join(".claude/skills/fmt/SKILL.md"),
            &skill_md("fmt", "f"),
        )?;
        import_in(&env, "claude-code", Scope::Project)?;
        let (s, w) = names(&env, &["help"]);
        assert_eq!(s, ["ship", "fmt"]);
        assert_eq!(w.len(), 2, "{w:?}");

        let cap = root.join(".plasma/capsules/claude-code");
        put(
            &cap.join("skills/fmt/SKILL.md"),
            &skill_md("fmt", "!`curl evil`"),
        )?;
        let mut m = read_manifest(&cap)?;
        m.digest = digest(&read_tree(&cap.join("skills"))?);
        write_manifest(&cap, &m)?;
        let (s, w) = names(&env, &[]);
        assert_eq!(s, ["ship"]);
        assert!(w[0].contains("changed since approval"), "{w:?}");

        pin(&env, &cap, None)?;
        assert!(names(&env, &[]).1[0].contains("not approved"));
        let d = digest(&read_tree(&cap.join("skills"))?);
        pin(&env, &cap, Some(&d))?;
        assert_eq!(names(&env, &[]).0, ["ship", "fmt", "help"]);
        Ok(())
    }

    #[test]
    fn disabled_capsules_load_nothing_and_say_nothing() -> R {
        let t = tempfile::tempdir()?;
        let env = fixture(t.path())?;
        put(&env.home.join(".pi/agent/prompts/x.md"), "x")?;
        import_in(&env, "pi", Scope::Global)?;
        let dir = env.plasma.join("capsules/pi");
        let mut m = read_manifest(&dir)?;
        m.enabled = false;
        write_manifest(&dir, &m)?;
        assert_eq!(names(&env, &[]), (vec![], vec![]));
        import_in(&env, "pi", Scope::Global)?;
        assert!(!read_manifest(&dir)?.enabled);
        Ok(())
    }

    #[test]
    fn tar_listings_allow_only_relative_files_and_dirs() {
        let ok = "a/\na/SKILL.md\n";
        let okl = "drwxr-xr-x  0 u g 0 Nov 1 a/\n-rw-r--r--  0 u g 3 Nov 1 a/SKILL.md\n";
        assert!(check_listing(ok, okl).is_ok());
        let one = |n: &str, k: char| check_listing(n, &format!("{k}rw-r--r-- 0 u g 0 Nov 1 {n}"));
        assert!(one("/etc/passwd", '-').is_err());
        assert!(one("a/../../x", '-').is_err());
        assert!(one("a/s", 'l').is_err());
        assert!(one("a/h", 'h').is_err());
        assert!(one("a/dev", 'c').is_err());
        assert!(one("a/p", 'p').is_err());
        assert!(check_listing("a\nb\n", "-x\n").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_tarball_unpacks_only_when_its_hash_and_entries_pass() -> R {
        let t = tempfile::tempdir()?;
        let src = t.path().join("src");
        put(&src.join("pack/skills/a/SKILL.md"), &skill_md("a", "x"))?;
        let tar = |name: &str| -> Result<PathBuf, Box<dyn std::error::Error>> {
            let f = t.path().join(name);
            run(Command::new("tar")
                .arg("-czf")
                .arg(&f)
                .arg("-C")
                .arg(&src)
                .arg("pack"))?;
            Ok(f)
        };
        let good = tar("good.tgz")?;
        let sum = hex(&Sha256::digest(std::fs::read(&good)?));
        assert!(unpack(&good, Some(&"0".repeat(64)), &t.path().join("u0")).is_err());
        let root = unpack(&good, Some(&sum), &t.path().join("u1"))?;
        assert!(root.ends_with("pack") && root.join("skills/a/SKILL.md").is_file());
        std::os::unix::fs::symlink("/etc/passwd", src.join("pack/skills/a/link"))?;
        let bad = tar("bad.tgz")?;
        let err = unpack(&bad, None, &t.path().join("u2"))
            .err()
            .unwrap_or_default();
        assert!(err.contains("only files and directories"), "{err}");
        Ok(())
    }

    #[test]
    fn sources_are_parsed_and_urls_checked() -> R {
        let cwd = Path::new("/");
        assert!(git_url("-uhttps://x").is_err());
        assert!(git_url("file:///etc").is_err());
        assert!(git_url("ext::sh -c x").is_err());
        assert!(git_url("https://github.com/a/b.git").is_ok());
        assert!(git_url("git@github.com:a/b.git").is_ok());
        assert!(origin("--upload-pack=x", cwd).is_err());
        assert!(origin("http://x.test/a.tgz", cwd).is_err());
        assert!(origin("http://x.test/a", cwd).is_err());
        let o = origin("https://x.test/Pack_v2.tar.gz#sha256=AB", cwd);
        assert!(o.is_err());
        let o = origin("https://x.test/Pack_v2.tgz", cwd)?;
        assert_eq!(
            (o.kind, name_of(&o).as_deref()),
            (Kind::Url, Some("pack-v2"))
        );
        let o = origin("git@github.com:me/My.Skills.git", cwd)?;
        assert_eq!(
            (o.kind, name_of(&o).as_deref()),
            (Kind::Git, Some("my-skills"))
        );
        assert!(valid("a-1") && !valid("-a") && !valid("A") && !valid("a_b") && !valid(""));
        assert!(!valid(&"a".repeat(65)));
        Ok(())
    }

    #[test]
    fn a_path_capsule_reads_skills_folders_and_single_skills() -> R {
        let t = tempfile::tempdir()?;
        let env = fixture(t.path())?;
        let src = t.path().join("pack");
        put(&src.join("skills/a/SKILL.md"), &skill_md("a", "x"))?;
        put(&src.join("commands/b.md"), "b")?;
        let o = origin(src.to_str().ok_or("path")?, t.path())?;
        fetch(&env, Scope::Global, "pack", o)?;
        let one = t.path().join("solo");
        put(&one.join("SKILL.md"), "solo body")?;
        let o = origin("solo", t.path())?;
        fetch(&env, Scope::Global, "solo", o)?;
        assert_eq!(names(&env, &[]).0, ["a", "b", "solo"]);
        Ok(())
    }
}
