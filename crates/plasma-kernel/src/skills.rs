//! Built-in skills and the skills, commands and plugins found on disk.

use std::collections::HashSet;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::agent::Def;
use crate::skill::{self, Plugin, Skill, Vars};

const BUILTIN: [(&str, &str); 2] = [
    ("review", include_str!("builtin/review.md")),
    ("init", include_str!("builtin/init.md")),
];

/// The longest description a listing keeps, in characters.
const DESC_CAP: usize = 1536;

/// How deep `commands/` subdirectories are read.
const DEPTH: usize = 4;

/// The largest file a scan reads, and what one scan may list and read in all;
/// past them it stops with a warning.
const MAX_FILE: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;
/// A folder listing longer than this is skipped whole: a cut of an unsorted
/// listing would keep an arbitrary subset.
const MAX_LISTED: usize = 5_000;
const MAX_FILES: usize = 4_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub const TOOL: &str = "skill";

/// `[skills]`: `enabled` offers skills at all; `model` lets the model load
/// them through the `skill` tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    pub enabled: bool,
    pub model: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: true,
            model: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Builtin,
    Global,
    Project,
    Plugin,
}

impl Origin {
    /// The `Skill.ListEntry` scope.
    pub fn scope(self) -> &'static str {
        match self {
            Self::Builtin => "bundled",
            Self::Global => "user",
            Self::Project => "project",
            Self::Plugin => "plugin",
        }
    }
}

/// A file or directory a scan read, as `(modified, length)`; `None` when it
/// was absent.
pub type Stamp = Option<(SystemTime, u64)>;

fn stamp(p: &Path) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().unwrap_or(UNIX_EPOCH), m.len()))
}

/// The stamp of something only its existence matters for, such as `.git`,
/// whose modified time moves with every git command.
const PRESENT: (SystemTime, u64) = (UNIX_EPOCH, u64::MAX);

fn presence(p: &Path) -> Stamp {
    p.exists().then_some(PRESENT)
}

/// One skill a scan found, before names are resolved.
#[derive(Debug, Clone)]
pub struct Found {
    pub skill: Skill,
    pub origin: Origin,
    /// Bare names a plugin's part also answers to, unless a skill or an
    /// earlier part has the name.
    pub bare: Vec<String>,
    /// The `Scan::found` position of the skill whose folder holds this one;
    /// it is dropped with its owner.
    pub owner: Option<usize>,
}

impl Found {
    pub fn new(skill: Skill, origin: Origin) -> Self {
        Self {
            skill,
            origin,
            bare: Vec::new(),
            owner: None,
        }
    }
}

/// What a loader found, highest precedence first, and the files it read.
#[derive(Debug, Default)]
pub struct Scan {
    pub found: Vec<Found>,
    pub warnings: Vec<String>,
    /// Plugin agents, each with the position of the skill whose folder holds it.
    pub agents: Vec<(Option<usize>, Def)>,
    /// A source that may hold more skills and agents could not be read, so
    /// something missing may only be missing for now.
    pub incomplete: bool,
    /// Everything the scan read or probed; an index built from it is current
    /// while none of them changed. Empty means never cached.
    pub stamps: Vec<(PathBuf, Stamp)>,
}

/// Where skills come from for a session directory: [`discover`] outside tests.
pub type Load = fn(&Path) -> Scan;

#[derive(Debug, Default)]
pub struct Index {
    pub skills: Vec<Skill>,
    /// Parallel to `skills`.
    pub origins: Vec<Origin>,
    pub warnings: Vec<String>,
    /// The agent types plugins ship, named `<plugin>:<agent>`.
    pub agents: Vec<Def>,
    /// See [`Scan::incomplete`].
    pub incomplete: bool,
    stamps: Vec<(PathBuf, Stamp)>,
}

impl Index {
    /// The skill `name` invokes, by its name or an alias, ignoring case.
    pub fn find(&self, name: &str) -> Option<&Skill> {
        skill::find(&self.skills, name)
    }

    /// Skills the model may load on its own.
    pub fn loadable(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().filter(|s| s.model)
    }

    /// Whether nothing the scan read has changed since.
    pub fn fresh(&self) -> bool {
        !self.stamps.is_empty()
            && self.stamps.iter().all(|(p, s)| match s {
                _ if *s == Some(PRESENT) => p.exists(),
                _ => stamp(p) == *s,
            })
    }
}

fn builtins() -> Vec<Skill> {
    BUILTIN
        .iter()
        .filter_map(|(name, src)| skill::parse(src, Path::new(""), name).ok())
        .collect()
}

/// Built-in skills first, then what `load` found in precedence order. A name
/// an earlier skill owns skips the later skill; aliases, and the bare names of
/// plugin parts, go to the first skill that asks for a name no skill is called.
pub fn build(dir: &Path, load: Load) -> Index {
    index(load(dir))
}

/// [`build`] from a scan already made.
pub fn index(scan: Scan) -> Index {
    let mut idx = Index {
        warnings: scan.warnings,
        incomplete: scan.incomplete,
        stamps: scan.stamps,
        ..Index::default()
    };
    let mut taken: HashSet<String> = HashSet::new();
    for s in builtins() {
        taken.insert(s.name.to_lowercase());
        idx.skills.push(s);
        idx.origins.push(Origin::Builtin);
    }
    let first = idx.skills.len();
    let agents = scan.agents;
    let mut skipped: HashSet<usize> = HashSet::new();
    for (i, f) in scan.found.into_iter().enumerate() {
        if f.owner.is_some_and(|o| skipped.contains(&o)) {
            skipped.insert(i);
            continue;
        }
        if !taken.insert(f.skill.name.to_lowercase()) {
            idx.warnings.push(format!(
                "`{}` is already registered; skipped {}",
                f.skill.name,
                f.skill.dir.display()
            ));
            skipped.insert(i);
            continue;
        }
        let mut s = f.skill;
        s.aliases.extend(f.bare);
        idx.skills.push(s);
        idx.origins.push(f.origin);
    }
    for (owner, d) in agents {
        if !owner.is_some_and(|o| skipped.contains(&o))
            && !idx.agents.iter().any(|a| a.name == d.name)
        {
            idx.agents.push(d);
        }
    }
    for s in &mut idx.skills[first..] {
        s.aliases.retain(|a| taken.insert(a.to_lowercase()));
    }
    idx
}

/// The skills a session in `dir` sees, found under the `HOME` directory.
pub fn discover(dir: &Path) -> Scan {
    match plasma_store::home_dir() {
        Some(home) => scan(&home, dir),
        None => Scan::default(),
    }
}

/// Reads every skill root for a session in `dir`, with `home` as the home
/// directory. What you own is read first, so the limits a scan shares cannot
/// be spent by a repository on its own skills before yours: personal skills
/// (`.plasma` before `.claude`), personal commands, plugins, then project
/// skills and commands from `dir` up to the repository root. The result is
/// ranked skills before commands before plugin parts, personal before project.
pub fn scan(home: &Path, dir: &Path) -> Scan {
    let mut w = Walk::default();
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let projects = w.projects(&dir, home);
    let trust_file = home.join(".plasma").join("trusted");
    let trust_stamp = stamp(&trust_file);
    w.stamps.push((trust_file, trust_stamp));
    let trusted_dirs: HashSet<PathBuf> = crate::prompt::trusted_in(home)
        .into_iter()
        .flat_map(|t| {
            let real = t.canonicalize().ok().filter(|r| *r != t);
            std::iter::once(t).chain(real)
        })
        .collect();
    let personal = [home.join(".plasma"), home.join(".claude")];
    for r in &personal {
        w.skills(&r.join("skills"), Origin::Global, None, true);
    }
    for r in &personal {
        w.commands(&r.join("commands"), Origin::Global, None, true);
    }
    w.plasma_plugins(&personal[0].join("plugins"));
    w.installed(
        &personal[1].join("plugins/installed_plugins.json"),
        &personal[1].join("settings.json"),
        &dir,
    );
    let mut project_layers = Vec::new();
    for p in &projects {
        let trusted = trusted_dirs.contains(p);
        for r in [".plasma", ".claude"] {
            let layer = p.join(r);
            if std::fs::symlink_metadata(&layer).is_ok_and(|m| m.is_symlink()) {
                w.stamps.push((layer.clone(), stamp(&layer)));
                w.warn(format!("{}: symlink; skipped", layer.display()));
                continue;
            }
            project_layers.push((p.as_path(), layer, trusted));
        }
    }
    for (p, layer, trusted) in &project_layers {
        w.skills(&layer.join("skills"), Origin::Project, Some(p), *trusted);
    }
    for (p, layer, trusted) in &project_layers {
        w.commands(&layer.join("commands"), Origin::Project, Some(p), *trusted);
    }
    w.ranked()
}

#[derive(Default)]
struct Walk {
    found: Vec<Found>,
    /// Parallel to `found`: its rank (0 personal skills, 1 project skills, 2
    /// personal and 3 project commands, 4 parts of plugin-shaped skill folders,
    /// 5 Plasma plugins, 6 Claude Code plugins).
    tiers: Vec<u8>,
    incomplete: bool,
    warnings: Vec<String>,
    agents: Vec<(Option<usize>, Def)>,
    stamps: Vec<(PathBuf, Stamp)>,
    seen: HashSet<PathBuf>,
    /// Command folders already listed, by real path, so a link loop ends.
    listed: HashSet<PathBuf>,
    entries: usize,
    files: usize,
    bytes: u64,
    capped: bool,
}

impl Walk {
    fn push(&mut self, f: Found, tier: u8) -> usize {
        self.found.push(f);
        self.tiers.push(tier);
        self.found.len() - 1
    }

    /// The scan with `found` in rank order (stable within a rank) and every
    /// position that points into it moved along.
    fn ranked(self) -> Scan {
        let mut order: Vec<usize> = (0..self.found.len()).collect();
        order.sort_by_key(|&i| (self.tiers[i], i));
        let mut at = vec![0; order.len()];
        for (new, &old) in order.iter().enumerate() {
            at[old] = new;
        }
        let mut slots: Vec<Option<Found>> = self.found.into_iter().map(Some).collect();
        let found = order
            .iter()
            .filter_map(|&i| slots[i].take())
            .map(|mut f| {
                f.owner = f.owner.map(|o| at[o]);
                f
            })
            .collect();
        Scan {
            found,
            warnings: self.warnings,
            agents: self
                .agents
                .into_iter()
                .map(|(o, d)| (o.map(|o| at[o]), d))
                .collect(),
            incomplete: self.incomplete,
            stamps: self.stamps,
        }
    }

    fn warn(&mut self, msg: String) {
        self.warnings.push(msg);
    }

    fn cap(&mut self) {
        if !std::mem::replace(&mut self.capped, true) {
            self.warn("the skill scan stopped at its size limit; some skills were not read".into());
        }
    }

    fn list(&mut self, dir: &Path) -> Vec<PathBuf> {
        self.stamps.push((dir.to_owned(), stamp(dir)));
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<_> = rd
            .flatten()
            .take(MAX_LISTED + 1)
            .map(|e| e.path())
            .collect();
        if paths.len() > MAX_LISTED {
            self.warn(format!(
                "{}: over {MAX_LISTED} entries; skipped",
                dir.display()
            ));
            return Vec::new();
        }
        paths.sort();
        let left = MAX_ENTRIES.saturating_sub(self.entries);
        if paths.len() > left {
            paths.truncate(left);
            self.cap();
        }
        self.entries += paths.len();
        paths
    }

    /// A regular file of at most 1 MiB, read as text. Anything else (a pipe,
    /// a device, a folder) is skipped without being opened.
    fn read(&mut self, file: &Path) -> Option<String> {
        self.stamps.push((file.to_owned(), stamp(file)));
        if std::fs::symlink_metadata(file).ok()?.is_symlink() {
            self.warn(format!("{}: symlink; skipped", file.display()));
            return None;
        }
        let m = std::fs::metadata(file).ok()?;
        if !m.is_file() {
            self.warn(format!("{}: not a regular file; skipped", file.display()));
            return None;
        }
        if m.len() > MAX_FILE {
            self.warn(format!("{}: over 1 MiB; skipped", file.display()));
            return None;
        }
        if self.files >= MAX_FILES || self.bytes + m.len() > MAX_BYTES {
            self.cap();
            return None;
        }
        self.files += 1;
        self.bytes += m.len();
        let mut text = String::new();
        std::fs::File::open(file)
            .ok()?
            .take(MAX_FILE)
            .read_to_string(&mut text)
            .ok()?;
        Some(text)
    }

    /// The directories a session in `dir` reads project skills from, nearest
    /// first: up to the repository root, else the nearest `.plasma` project
    /// root, never the home directory.
    fn projects(&mut self, dir: &Path, home: &Path) -> Vec<PathBuf> {
        let homes: Vec<PathBuf> = [Some(home.to_owned()), home.canonicalize().ok()]
            .into_iter()
            .flatten()
            .collect();
        let mut out = Vec::new();
        let mut git = false;
        for d in dir.ancestors() {
            if homes.iter().any(|h| h == d) {
                break;
            }
            out.push(d.to_owned());
            let dot = d.join(".git");
            self.stamps.push((dot.clone(), presence(&dot)));
            if dot.exists() {
                git = true;
                break;
            }
        }
        if !git {
            let root = crate::prompt::root(dir);
            let n = out.iter().position(|d| *d == root).map_or(1, |p| p + 1);
            out.truncate(n);
        }
        out
    }

    /// For `Origin::Project` (`confine = Some(project_root)`), rejects symlinks
    /// and verifies canonical confinement inside `project_root`. Missing paths
    /// are stamped and return `false` without warning.
    fn confined_dir(&mut self, dir: &Path, confine: Option<&Path>) -> bool {
        let Some(proj) = confine else {
            return true;
        };
        let Ok(meta) = std::fs::symlink_metadata(dir) else {
            self.stamps.push((dir.to_owned(), stamp(dir)));
            return false;
        };
        if meta.is_symlink() {
            self.stamps.push((dir.to_owned(), stamp(dir)));
            self.warn(format!("{}: symlink; skipped", dir.display()));
            return false;
        }
        if !meta.is_dir() {
            return false;
        }
        match dir.canonicalize() {
            Ok(real) if real.starts_with(proj) => true,
            Ok(_) => {
                self.stamps.push((dir.to_owned(), stamp(dir)));
                self.warn(format!(
                    "{}: resolves outside project root; skipped",
                    dir.display()
                ));
                false
            }
            Err(_) => false,
        }
    }

    /// `<root>/<name>/SKILL.md` for each folder; a folder holding `commands`,
    /// `agents` or `skills` is also a plugin named for it.
    fn skills(&mut self, root: &Path, origin: Origin, confine: Option<&Path>, trusted: bool) {
        if !self.confined_dir(root, confine) {
            return;
        }
        for d in self.list(root) {
            let Some(name) = d.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if name.eq_ignore_ascii_case("synced") {
                continue;
            }
            if !self.confined_dir(&d, confine) {
                continue;
            }
            let Some(mut s) = self.skill(&d, &name, confine, trusted) else {
                continue;
            };
            let mut shaped = false;
            for part in ["commands", "agents", "skills"] {
                let p = d.join(part);
                self.stamps.push((p.clone(), stamp(&p)));
                let ok = if confine.is_some() {
                    std::fs::symlink_metadata(&p).is_ok_and(|m| !m.is_symlink() && m.is_dir())
                        && p.canonicalize()
                            .is_ok_and(|r| confine.is_none_or(|proj| r.starts_with(proj)))
                } else {
                    p.is_dir()
                };
                shaped |= ok;
            }
            let plugin = shaped.then(|| plugin_name(&name)).flatten();
            if let Some(p) = &plugin {
                s.plugin = Some(Plugin {
                    name: p.clone(),
                    root: d.clone(),
                });
            }
            let tier = if origin == Origin::Global { 0 } else { 1 };
            let at = self.push(Found::new(s, origin), tier);
            if let Some(p) = plugin {
                self.components(&Plugin { name: p, root: d }, Some(at), 4, confine, trusted);
            }
        }
    }

    /// The skill in folder `d`, when it holds a `SKILL.md` no earlier root
    /// already read through another path.
    fn skill(
        &mut self,
        d: &Path,
        name: &str,
        confine: Option<&Path>,
        trusted: bool,
    ) -> Option<Skill> {
        let file = d.join("SKILL.md");
        let src = self.read(&file)?;
        let real = d.canonicalize().ok()?;
        if let Some(proj) = confine
            && (!real.starts_with(proj) || !file.canonicalize().is_ok_and(|f| f.starts_with(proj)))
        {
            self.warn(format!(
                "{}: resolves outside project root; skipped",
                file.display()
            ));
            return None;
        }
        if !self.seen.insert(real) {
            return None;
        }
        match skill::parse(&src, d, name) {
            Ok(mut s) => {
                s.trusted = trusted;
                Some(s)
            }
            Err(e) => {
                self.warnings.push(format!("{}: {e}", file.display()));
                None
            }
        }
    }

    /// `<dir>/**.md`: a command named for its path, `/` read as `:`.
    fn commands(&mut self, dir: &Path, origin: Origin, confine: Option<&Path>, trusted: bool) {
        let tier = if origin == Origin::Global { 2 } else { 3 };
        for (_, mut s) in self.command_files("", dir, 0, confine) {
            s.trusted = trusted;
            self.push(Found::new(s, origin), tier);
        }
    }

    fn command_files(
        &mut self,
        prefix: &str,
        dir: &Path,
        depth: usize,
        confine: Option<&Path>,
    ) -> Vec<(String, Skill)> {
        let mut out = Vec::new();
        if depth > DEPTH || !self.confined_dir(dir, confine) {
            return out;
        }
        if !dir.canonicalize().is_ok_and(|c| self.listed.insert(c)) {
            return out;
        }
        for p in self.list(dir) {
            let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if confine.is_some() && std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_symlink()) {
                self.warn(format!("{}: symlink; skipped", p.display()));
                continue;
            }
            if p.is_dir() {
                let sub = format!("{prefix}{name}:");
                out.extend(self.command_files(&sub, &p, depth + 1, confine));
                continue;
            }
            let Some(stem) = name.strip_suffix(".md").filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(src) = self.read(&p) else {
                continue;
            };
            let Ok(real) = p.canonicalize() else {
                continue;
            };
            if let Some(proj) = confine
                && !real.starts_with(proj)
            {
                self.warn(format!(
                    "{}: resolves outside project root; skipped",
                    p.display()
                ));
                continue;
            }
            if !self.seen.insert(real) {
                continue;
            }
            let cmd = format!("{prefix}{stem}");
            if !skill::valid_name(&cmd) {
                self.warnings.push(format!(
                    "{}: `{cmd}` is not a valid command name",
                    p.display()
                ));
                continue;
            }
            match skill::parse(&src, dir, &cmd) {
                Ok(mut s) => {
                    cmd.clone_into(&mut s.name);
                    s.aliases.clear();
                    out.push((cmd, s));
                }
                Err(e) => self.warnings.push(format!("{}: {e}", p.display())),
            }
        }
        out
    }

    /// The skills, commands and root skill of a plugin; `owner` is the skill
    /// whose folder is the plugin, when it is one.
    fn components(
        &mut self,
        plugin: &Plugin,
        owner: Option<usize>,
        tier: u8,
        confine: Option<&Path>,
        trusted: bool,
    ) {
        let root = &plugin.root;
        let add = |w: &mut Self, mut s: Skill, bare: Vec<String>| {
            s.plugin = Some(plugin.clone());
            s.trusted = trusted;
            let mut f = Found::new(s, Origin::Plugin);
            f.bare = bare;
            f.owner = owner;
            w.push(f, tier);
        };
        if owner.is_none()
            && let Some(src) = self.read(&root.join("SKILL.md"))
        {
            match skill::parse(&src, root, &plugin.name) {
                Ok(s) => {
                    let (s, bare) = namespaced(s, &plugin.name);
                    add(self, s, bare);
                }
                Err(e) => self
                    .warnings
                    .push(format!("{}: {e}", root.join("SKILL.md").display())),
            }
        }
        let skills_dir = root.join("skills");
        if self.confined_dir(&skills_dir, confine) {
            for d in self.list(&skills_dir) {
                let Some(name) = d.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                    continue;
                };
                if !self.confined_dir(&d, confine) {
                    continue;
                }
                if let Some(s) = self.skill(&d, &name, confine, trusted) {
                    let (s, bare) = namespaced(s, &plugin.name);
                    add(self, s, bare);
                }
            }
        }
        for (cmd, mut s) in self.command_files("", &root.join("commands"), 0, confine) {
            s.name = format!("{}:{cmd}", plugin.name);
            add(self, s, vec![cmd]);
        }
        let agents_dir = root.join("agents");
        if self.confined_dir(&agents_dir, confine) {
            for p in self.list(&agents_dir) {
                let hidden = p
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'));
                if hidden || p.extension().is_none_or(|x| x != "md") {
                    continue;
                }
                if let Some(proj) = confine
                    && !p.canonicalize().is_ok_and(|r| r.starts_with(proj))
                {
                    continue;
                }
                if let Some(mut d) = self.read(&p).and_then(|src| crate::agent::parse(&src)) {
                    d.name = format!("{}:{}", plugin.name, d.name);
                    d.tools = d
                        .tools
                        .map(|t| t.iter().map(|n| crate::agent::claude_tool(n)).collect());
                    d.deny = d
                        .deny
                        .iter()
                        .map(|n| crate::agent::claude_tool(n))
                        .collect();
                    self.agents.push((owner, d));
                }
            }
        }
    }

    /// `<root>/<plugin>/` for each folder.
    fn plasma_plugins(&mut self, root: &Path) {
        for d in self.list(root) {
            let hint = d
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_owned();
            self.plugin(&d, &hint, 5);
        }
    }

    fn plugin(&mut self, root: &Path, hint: &str, tier: u8) {
        if !root.is_dir() || !root.canonicalize().is_ok_and(|c| self.seen.insert(c)) {
            return;
        }
        let manifest = self.read(&root.join(".claude-plugin/plugin.json"));
        let named = manifest
            .and_then(|m| serde_json::from_str::<Value>(&m).ok())
            .and_then(|v| v.get("name")?.as_str().map(str::to_owned));
        let Some(name) = plugin_name(named.as_deref().unwrap_or(hint)) else {
            self.warnings
                .push(format!("{}: plugin has no usable name", root.display()));
            return;
        };
        let plugin = Plugin {
            name,
            root: root.to_owned(),
        };
        self.components(&plugin, None, tier, None, true);
    }

    /// The plugins Claude Code installed, from its `installed_plugins.json`;
    /// a project or local install counts only inside its project.
    fn installed(&mut self, file: &Path, settings: &Path, dir: &Path) {
        let Some(text) = self.read(file) else {
            self.incomplete |= file.exists();
            return;
        };
        let off: HashSet<String> = self
            .read(settings)
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("enabledPlugins")?.as_object().cloned())
            .map(|m| {
                m.into_iter()
                    .filter(|(_, v)| *v == Value::Bool(false))
                    .map(|(k, _)| k)
                    .collect()
            })
            .unwrap_or_default();
        let warn = |w: &mut Self, why: &str| w.warnings.push(format!("{}: {why}", file.display()));
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            warn(self, "not valid JSON; Claude Code plugins skipped");
            self.incomplete = true;
            return;
        };
        let Some(plugins) = v.get("plugins").and_then(Value::as_object) else {
            warn(self, "no `plugins` object; Claude Code plugins skipped");
            self.incomplete = true;
            return;
        };
        for (key, entry) in plugins {
            if off.contains(key) {
                continue;
            }
            let entries = match entry {
                Value::Array(a) => a.iter().collect(),
                one => vec![one],
            };
            let path = entries.iter().find_map(|e| {
                let local = e.get("projectPath").and_then(Value::as_str);
                let inside = |p: &str| {
                    let real = Path::new(p).canonicalize();
                    dir.starts_with(real.as_deref().unwrap_or(Path::new(p)))
                };
                if local.is_some_and(|p| !inside(p)) {
                    return None;
                }
                e.get("installPath")?.as_str().map(PathBuf::from)
            });
            match path {
                Some(p) => self.plugin(&p, key.split('@').next().unwrap_or(key), 6),
                None => warn(self, &format!("`{key}` has no installPath; skipped")),
            }
        }
    }
}

/// `plugin` with forbidden characters read as `-`; `None` when nothing is left.
fn plugin_name(raw: &str) -> Option<String> {
    let name: String = raw
        .trim()
        .chars()
        .map(|c| {
            if matches!(c, ':' | '/' | '\\' | ' ') || !skill::valid_name(&c.to_string()) {
                '-'
            } else {
                c
            }
        })
        .collect();
    (name.chars().any(|c| c != '-') && skill::valid_name(&name)).then_some(name)
}

/// The skill named `<plugin>:<name>`, `name: <plugin>:x` kept as is, and the
/// bare names it also answers to.
fn namespaced(mut s: Skill, plugin: &str) -> (Skill, Vec<String>) {
    let local = |n: &str| match n.get(..plugin.len() + 1) {
        Some(h) if h.ends_with(':') && h[..plugin.len()].eq_ignore_ascii_case(plugin) => {
            n[plugin.len() + 1..].to_owned()
        }
        _ => n.to_owned(),
    };
    let full = |n: &str| format!("{plugin}:{}", local(n));
    let mut bare = vec![local(&s.name)];
    bare.extend(s.aliases.iter().map(|a| local(a)));
    s.aliases = s.aliases.iter().map(|a| full(a)).collect();
    s.name = full(&s.name);
    bare.retain(|b| skill::valid_name(b));
    (s, bare)
}

/// The `` !`cmd` `` lines `name` runs, in order, arguments substituted.
pub fn commands(
    name: &str,
    args: &str,
    skills: &[Skill],
    vars: &Vars<'_>,
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    skill::expand(name, args, skills, vars, &mut |c| {
        out.push(c.to_owned());
        Ok(String::new())
    })?;
    Ok(out)
}

/// Expands `name` with each command replaced by its output from `outs`, in
/// the order [`commands`] listed them.
pub fn fill(
    name: &str,
    args: &str,
    skills: &[Skill],
    vars: &Vars<'_>,
    outs: Vec<String>,
) -> Result<String, String> {
    let mut it = outs.into_iter();
    skill::expand(name, args, skills, vars, &mut |c| {
        it.next().ok_or_else(|| format!("!`{c}` has no output"))
    })
}

/// `(tool, glob)` pairs for `allowed-tools` entries: `Bash(git add *)` allows
/// matching shell commands, a bare `Read` allows every read. Names plasma has
/// no tool for are left out.
pub fn grants(allowed: &[String]) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for item in allowed {
        let (name, spec) = match item.split_once('(') {
            Some((n, r)) => (n.trim(), Some(r.trim_end().trim_end_matches(')').trim())),
            None => (item.trim(), None),
        };
        let tool = match name.to_ascii_lowercase().as_str() {
            "bash" | "shell" => "shell",
            "read" => "read",
            "write" => "write",
            "edit" => "edit",
            "glob" => "glob",
            "grep" => "grep",
            "webfetch" | "web_fetch" => "web_fetch",
            "websearch" | "web_search" => "web_search",
            _ => continue,
        };
        match spec.filter(|s| !s.is_empty()) {
            None => out.push((tool, "*".to_owned())),
            Some(s) => match s.strip_suffix(":*") {
                Some(prefix) => {
                    out.push((tool, prefix.to_owned()));
                    out.push((tool, format!("{prefix} *")));
                }
                None => out.push((tool, s.to_owned())),
            },
        }
    }
    out
}

fn collapse(s: &str) -> String {
    skill::clean(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// The `skill` tool: its description is a short instruction and the listing
/// of the skills the model may load, one line each, all within `budget`
/// characters. Names come first, in order; past the budget the rest is
/// counted (`…and N more`). Descriptions (with `when_to_use`, capped at 1,536
/// characters) are kept in order while the budget lasts; later skills keep
/// only their names.
pub fn spec<'a>(
    skills: impl Iterator<Item = &'a Skill>,
    budget: usize,
) -> (String, serde_json::Value) {
    let mut d = "Load a skill: instructions for a task. Use one when the task matches its description. Skills:"
        .to_owned();
    let items: Vec<(&str, String)> = skills
        .map(|s| {
            let text = collapse(&format!("{} {}", s.description, s.when));
            (s.name.as_str(), text.chars().take(DESC_CAP).collect())
        })
        .collect();
    let total = items.len();
    let tail = |shown: usize| match total - shown {
        0 => String::new(),
        n => format!("\n…and {n} more"),
    };
    let cost = |name: &str| "\n- ".len() + name.len();
    let mut shown = total;
    let mut used = d.len() + items.iter().map(|(n, _)| cost(n)).sum::<usize>();
    while shown > 0 && used + tail(shown).len() > budget {
        shown -= 1;
        used -= cost(items[shown].0);
    }
    let tail = tail(shown);
    let mut left = budget.saturating_sub(used + tail.len());
    let mut full = true;
    for (name, text) in &items[..shown] {
        d.push_str("\n- ");
        d.push_str(name);
        let extra = ": ".len() + text.len();
        if !text.is_empty() && full && extra <= left {
            left -= extra;
            d.push_str(": ");
            d.push_str(text);
        } else if !text.is_empty() {
            full = false;
        }
    }
    d.push_str(&tail);
    let schema = serde_json::json!({
        "type": "object",
        "properties": {
            "name": { "type": "string" },
            "arguments": { "type": "string" },
        },
        "required": ["name"],
        "additionalProperties": false,
    });
    (d, schema)
}

/// Sets `key = lit` (a TOML literal) in `[table]` of `file`, keeping every
/// other byte as written.
pub fn persist(file: &Path, table: &str, key: &str, lit: &str) -> Result<(), String> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    let header = |l: &str| {
        let t = l.trim();
        t.starts_with('[').then(|| {
            t.trim_start_matches('[')
                .split(']')
                .next()
                .unwrap_or("")
                .trim()
                .to_owned()
        })
    };
    let line = format!("{key} = {lit}");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    let own = |l: &str| {
        l.trim_start()
            .strip_prefix(key)
            .is_some_and(|r| r.trim_start().starts_with('='))
    };
    if table.is_empty() {
        let b = (0..lines.len())
            .find(|&i| header(&lines[i]).is_some())
            .unwrap_or(lines.len());
        match (0..b).find(|&i| own(&lines[i])) {
            Some(i) => lines[i] = line,
            None => {
                let at = (0..b)
                    .rev()
                    .find(|&i| !lines[i].trim().is_empty())
                    .map_or(0, |i| i + 1);
                lines.insert(at, line);
            }
        }
    } else {
        match lines
            .iter()
            .position(|l| header(l).as_deref() == Some(table))
        {
            Some(a) => {
                let b = (a + 1..lines.len())
                    .find(|&i| header(&lines[i]).is_some())
                    .unwrap_or(lines.len());
                match (a + 1..b).find(|&i| own(&lines[i])) {
                    Some(i) => lines[i] = line,
                    None => lines.insert(a + 1, line),
                }
            }
            None => {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push(format!("[{table}]"));
                lines.push(line);
            }
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    let parsed: toml::Table =
        toml::from_str(&out).map_err(|e| format!("{}: {e}", file.display()))?;
    let want = toml::from_str::<toml::Table>(&format!("v = {lit}"))
        .ok()
        .and_then(|mut t| t.remove("v"));
    let actual = if table.is_empty() {
        parsed.get(key)
    } else {
        parsed.get(table).and_then(|s| s.get(key))
    };
    if actual != want.as_ref() {
        let target = if table.is_empty() {
            key.to_owned()
        } else {
            format!("[{table}]")
        };
        return Err(format!("{}: edit {target} by hand", file.display()));
    }
    crate::mcpcfg::save(file, &out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persist_edits_the_table_in_place_and_keeps_everything_else() -> Result<(), String> {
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
            "# mine\nmodel = \"a/b\"  # keep\n\n[skills]\nenabled = false\n# note\nmodel = true\n\n[tui]\nx = 1\n"
        );
        let fresh = dir.path().join("new.toml");
        persist(&fresh, "skills", "model", "true")?;
        assert_eq!(
            std::fs::read_to_string(&fresh).map_err(|e| e.to_string())?,
            "[skills]\nmodel = true\n"
        );
        std::fs::write(&file, "skills = { model = true }\n").map_err(|e| e.to_string())?;
        assert!(persist(&file, "skills", "model", "false").is_err());
        Ok(())
    }

    #[test]
    fn persist_writes_a_string_value_into_another_table() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "[skills]\nmodel = true\n").map_err(|e| e.to_string())?;
        persist(&file, "compaction", "at", "\"80%\"")?;
        persist(&file, "compaction", "at", "\"90%\"")?;
        assert_eq!(
            std::fs::read_to_string(&file).map_err(|e| e.to_string())?,
            "[skills]\nmodel = true\n\n[compaction]\nat = \"90%\"\n"
        );
        Ok(())
    }

    #[test]
    fn persist_writes_top_level_key_in_place() -> Result<(), String> {
        let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "# top\nmodel = \"a/b\"\n\n[skills]\nmodel = true\n")
            .map_err(|e| e.to_string())?;
        persist(&file, "", "yolo", "false")?;
        persist(&file, "", "yolo", "true")?;
        assert_eq!(
            std::fs::read_to_string(&file).map_err(|e| e.to_string())?,
            "# top\nmodel = \"a/b\"\nyolo = true\n\n[skills]\nmodel = true\n"
        );
        let fresh = dir.path().join("fresh.toml");
        persist(&fresh, "", "yolo", "false")?;
        assert_eq!(
            std::fs::read_to_string(&fresh).map_err(|e| e.to_string())?,
            "yolo = false\n"
        );
        Ok(())
    }

    #[test]
    fn allowed_tools_become_tool_globs() {
        let a = |s: &[&str]| grants(&s.iter().map(|x| (*x).to_owned()).collect::<Vec<_>>());
        assert_eq!(
            a(&[
                "Bash(git add *)",
                "Bash(git commit:*)",
                "Read",
                "Edit(src/**)",
                "Mystery"
            ]),
            [
                ("shell", "git add *".to_owned()),
                ("shell", "git commit".to_owned()),
                ("shell", "git commit *".to_owned()),
                ("read", "*".to_owned()),
                ("edit", "src/**".to_owned()),
            ]
        );
    }
}
