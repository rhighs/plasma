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

const DESC_CAP: usize = 1536;

const DEPTH: usize = 4;

const MAX_FILE: u64 = 1024 * 1024;
const MAX_ENTRIES: usize = 20_000;
const MAX_LISTED: usize = 5_000;
const MAX_FILES: usize = 4_000;
const MAX_BYTES: u64 = 16 * 1024 * 1024;

pub const TOOL: &str = "skill";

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
    pub fn scope(self) -> &'static str {
        match self {
            Self::Builtin => "bundled",
            Self::Global => "user",
            Self::Project => "project",
            Self::Plugin => "plugin",
        }
    }
}

pub type Stamp = Option<(SystemTime, u64)>;

fn stamp(p: &Path) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    Some((m.modified().unwrap_or(UNIX_EPOCH), m.len()))
}

const PRESENT: (SystemTime, u64) = (UNIX_EPOCH, u64::MAX);

fn presence(p: &Path) -> Stamp {
    p.exists().then_some(PRESENT)
}

#[derive(Debug, Clone)]
pub struct Found {
    pub skill: Skill,
    pub origin: Origin,
    pub bare: Vec<String>,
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

#[derive(Debug, Default)]
pub struct Scan {
    pub found: Vec<Found>,
    pub warnings: Vec<String>,
    pub agents: Vec<(Option<usize>, Def)>,
    pub incomplete: bool,
    pub stamps: Vec<(PathBuf, Stamp)>,
}

pub type Load = fn(&Path) -> Scan;

#[derive(Debug, Default)]
pub struct Index {
    pub skills: Vec<Skill>,
    pub origins: Vec<Origin>,
    pub warnings: Vec<String>,
    pub agents: Vec<Def>,
    pub incomplete: bool,
    stamps: Vec<(PathBuf, Stamp)>,
}

impl Index {
    pub fn find(&self, name: &str) -> Option<&Skill> {
        skill::find(&self.skills, name)
    }

    pub fn loadable(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().filter(|s| s.model)
    }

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

pub fn build(dir: &Path, load: Load) -> Index {
    index(load(dir))
}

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

pub fn discover(dir: &Path) -> Scan {
    match plasma_store::home_dir() {
        Some(home) => scan(&home, dir),
        None => Scan::default(),
    }
}

pub fn scan(home: &Path, dir: &Path) -> Scan {
    let mut w = Walk::default();
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let projects = w.projects(&dir, home);
    let personal = [home.join(".plasma"), home.join(".claude")];
    for r in &personal {
        w.skills(&r.join("skills"), Origin::Global, None);
    }
    for r in &personal {
        w.commands(&r.join("commands"), Origin::Global, None);
    }
    w.plasma_plugins(&personal[0].join("plugins"));
    w.installed(
        &personal[1].join("plugins/installed_plugins.json"),
        &personal[1].join("settings.json"),
        &dir,
    );
    let mut project_layers = Vec::new();
    for p in &projects {
        for r in [".plasma", ".claude"] {
            let layer = p.join(r);
            if std::fs::symlink_metadata(&layer).is_ok_and(|m| m.is_symlink()) {
                w.stamps.push((layer.clone(), stamp(&layer)));
                w.warn(format!("{}: symlink; skipped", layer.display()));
                continue;
            }
            project_layers.push((p.as_path(), layer));
        }
    }
    for (p, layer) in &project_layers {
        w.skills(&layer.join("skills"), Origin::Project, Some(p));
    }
    for (p, layer) in &project_layers {
        w.commands(&layer.join("commands"), Origin::Project, Some(p));
    }
    w.ranked()
}

#[derive(Default)]
struct Walk {
    found: Vec<Found>,
    tiers: Vec<u8>,
    incomplete: bool,
    warnings: Vec<String>,
    agents: Vec<(Option<usize>, Def)>,
    stamps: Vec<(PathBuf, Stamp)>,
    seen: HashSet<PathBuf>,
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

    fn skills(&mut self, root: &Path, origin: Origin, confine: Option<&Path>) {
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
            let Some(mut s) = self.skill(&d, &name, confine) else {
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
                self.components(&Plugin { name: p, root: d }, Some(at), 4, confine);
            }
        }
    }

    fn skill(&mut self, d: &Path, name: &str, confine: Option<&Path>) -> Option<Skill> {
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
            Ok(s) => Some(s),
            Err(e) => {
                self.warnings.push(format!("{}: {e}", file.display()));
                None
            }
        }
    }

    fn commands(&mut self, dir: &Path, origin: Origin, confine: Option<&Path>) {
        let tier = if origin == Origin::Global { 2 } else { 3 };
        for (_, s) in self.command_files("", dir, 0, confine) {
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

    fn components(
        &mut self,
        plugin: &Plugin,
        owner: Option<usize>,
        tier: u8,
        confine: Option<&Path>,
    ) {
        let root = &plugin.root;
        let add = |w: &mut Self, mut s: Skill, bare: Vec<String>| {
            s.plugin = Some(plugin.clone());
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
                if let Some(s) = self.skill(&d, &name, confine) {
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
                    self.agents.push((owner, d));
                }
            }
        }
    }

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
        self.components(&plugin, None, tier, None);
    }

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
            let mut applicable = false;
            let path = entries.iter().find_map(|e| {
                let local = e.get("projectPath").and_then(Value::as_str);
                let inside = |p: &str| {
                    let real = Path::new(p).canonicalize();
                    dir.starts_with(real.as_deref().unwrap_or(Path::new(p)))
                };
                if local.is_some_and(|p| !inside(p)) {
                    return None;
                }
                applicable = true;
                e.get("installPath")?.as_str().map(PathBuf::from)
            });
            match path {
                Some(p) => self.plugin(&p, key.split('@').next().unwrap_or(key), 6),
                None if applicable => warn(self, &format!("`{key}` has no installPath; skipped")),
                None => {}
            }
        }
    }
}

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

fn collapse(s: &str) -> String {
    skill::clean(s)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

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

pub use crate::config_edit::persist;
