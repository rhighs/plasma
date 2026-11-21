//! Built-in skills and the skills, commands and plugins found on disk.

use std::collections::{HashMap, HashSet};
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

/// One skill a scan found, before names are resolved.
#[derive(Debug, Clone)]
pub struct Found {
    pub skill: Skill,
    pub origin: Origin,
    /// Bare names a plugin's component also answers to unless another
    /// command or skill owns, or shares, the name.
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
    stamps: Vec<(PathBuf, Stamp)>,
}

impl Index {
    /// The skill `name` invokes, by its name or an alias, ignoring case.
    pub fn find(&self, name: &str) -> Option<&Skill> {
        skill::find(&self.skills, name)
    }

    /// The skills the model may load.
    pub fn for_model(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().filter(|s| s.model)
    }

    /// Whether nothing the scan read has changed since.
    pub fn fresh(&self) -> bool {
        !self.stamps.is_empty() && self.stamps.iter().all(|(p, s)| stamp(p) == *s)
    }
}

fn builtins() -> Vec<Skill> {
    BUILTIN
        .iter()
        .filter_map(|(name, src)| skill::parse(src, Path::new(""), name).ok())
        .collect()
}

/// Built-in skills first, then what `load` found in precedence order. A name
/// an earlier skill owns skips the later skill; aliases and bare plugin names
/// go only to names nothing else uses.
pub fn build(dir: &Path, load: Load) -> Index {
    index(load(dir))
}

/// [`build`] from a scan already made.
pub fn index(scan: Scan) -> Index {
    let mut idx = Index {
        warnings: scan.warnings,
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
    let mut bare: Vec<(usize, String)> = Vec::new();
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
        bare.extend(f.bare.into_iter().map(|b| (idx.skills.len(), b)));
        idx.skills.push(f.skill);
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
    let mut claims: HashMap<String, Vec<usize>> = HashMap::new();
    for (at, b) in bare {
        let owners = claims.entry(b.to_lowercase()).or_default();
        if !owners.contains(&at) {
            owners.push(at);
        }
    }
    let mut claims: Vec<_> = claims.into_iter().collect();
    claims.sort();
    for (name, owners) in claims {
        if let [at] = owners[..]
            && taken.insert(name.clone())
        {
            idx.skills[at].aliases.push(name);
        }
    }
    idx
}

/// The skills a session in `dir` sees, found under the `HOME` directory.
pub fn discover(dir: &Path) -> Scan {
    match std::env::var_os("HOME") {
        Some(home) => scan(Path::new(&home), dir),
        None => Scan::default(),
    }
}

/// Reads every skill root for a session in `dir`, with `home` as the home
/// directory: personal skills (`.plasma` before `.claude`), project skills
/// from `dir` up to the repository root, commands, then plugins.
pub fn scan(home: &Path, dir: &Path) -> Scan {
    let mut w = Walk::default();
    let dir = dir.canonicalize().unwrap_or_else(|_| dir.to_owned());
    let projects = w.projects(&dir, home);
    let personal = [home.join(".plasma"), home.join(".claude")];
    for r in &personal {
        w.skills(&r.join("skills"), Origin::Global);
    }
    for p in &projects {
        for r in [".plasma", ".claude"] {
            w.skills(&p.join(r).join("skills"), Origin::Project);
        }
    }
    for r in &personal {
        w.commands(&r.join("commands"), Origin::Global);
    }
    for p in &projects {
        for r in [".plasma", ".claude"] {
            w.commands(&p.join(r).join("commands"), Origin::Project);
        }
    }
    w.found.append(&mut w.bundles);
    w.plasma_plugins(&personal[0].join("plugins"));
    w.installed(&personal[1].join("plugins/installed_plugins.json"), &dir);
    Scan {
        found: w.found,
        warnings: w.warnings,
        agents: w.agents,
        stamps: w.stamps,
    }
}

#[derive(Default)]
struct Walk {
    found: Vec<Found>,
    /// Components of plugin-shaped skill folders; they rank with plugins.
    bundles: Vec<Found>,
    warnings: Vec<String>,
    agents: Vec<(Option<usize>, Def)>,
    stamps: Vec<(PathBuf, Stamp)>,
    seen: HashSet<PathBuf>,
}

impl Walk {
    fn list(&mut self, dir: &Path) -> Vec<PathBuf> {
        self.stamps.push((dir.to_owned(), stamp(dir)));
        let Ok(rd) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut paths: Vec<_> = rd.flatten().map(|e| e.path()).collect();
        paths.sort();
        paths
    }

    fn read(&mut self, file: &Path) -> Option<String> {
        self.stamps.push((file.to_owned(), stamp(file)));
        std::fs::read_to_string(file).ok()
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
            self.stamps.push((dot.clone(), stamp(&dot)));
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

    /// `<root>/<name>/SKILL.md` for each folder; a folder holding `commands`,
    /// `agents` or `skills` is also a plugin named for it.
    fn skills(&mut self, root: &Path, origin: Origin) {
        for d in self.list(root) {
            let Some(name) = d.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if name.eq_ignore_ascii_case("synced") {
                continue;
            }
            let Some(mut s) = self.skill(&d, &name) else {
                continue;
            };
            let mut shaped = false;
            for part in ["commands", "agents", "skills"] {
                let p = d.join(part);
                self.stamps.push((p.clone(), stamp(&p)));
                shaped |= p.is_dir();
            }
            let at = self.found.len();
            let plugin = shaped.then(|| plugin_name(&name)).flatten();
            if let Some(p) = &plugin {
                s.plugin = Some(Plugin {
                    name: p.clone(),
                    root: d.clone(),
                });
            }
            self.found.push(Found::new(s, origin));
            if let Some(p) = plugin {
                self.components(&Plugin { name: p, root: d }, Some(at));
            }
        }
    }

    /// The skill in folder `d`, when it holds a `SKILL.md` no earlier root
    /// already read through another path.
    fn skill(&mut self, d: &Path, name: &str) -> Option<Skill> {
        let file = d.join("SKILL.md");
        let src = self.read(&file)?;
        if !self.seen.insert(d.canonicalize().ok()?) {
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

    /// `<dir>/**.md`: a command named for its path, `/` read as `:`.
    fn commands(&mut self, dir: &Path, origin: Origin) {
        for (_, s) in self.command_files("", dir, 0) {
            self.found.push(Found::new(s, origin));
        }
    }

    fn command_files(&mut self, prefix: &str, dir: &Path, depth: usize) -> Vec<(String, Skill)> {
        let mut out = Vec::new();
        if depth > DEPTH {
            return out;
        }
        for p in self.list(dir) {
            let Some(name) = p.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            if p.is_dir() {
                let sub = format!("{prefix}{name}:");
                out.extend(self.command_files(&sub, &p, depth + 1));
                continue;
            }
            let Some(stem) = name.strip_suffix(".md").filter(|s| !s.is_empty()) else {
                continue;
            };
            let Some(src) = self.read(&p) else {
                continue;
            };
            if !p.canonicalize().is_ok_and(|c| self.seen.insert(c)) {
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
    fn components(&mut self, plugin: &Plugin, owner: Option<usize>) {
        let root = &plugin.root;
        let add = |w: &mut Self, mut s: Skill, bare: Vec<String>| {
            s.plugin = Some(plugin.clone());
            let mut f = Found::new(s, Origin::Plugin);
            f.bare = bare;
            f.owner = owner;
            if owner.is_some() {
                w.bundles.push(f);
            } else {
                w.found.push(f);
            }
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
        for d in self.list(&root.join("skills")) {
            let Some(name) = d.file_name().and_then(|n| n.to_str()).map(str::to_owned) else {
                continue;
            };
            if let Some(s) = self.skill(&d, &name) {
                let (s, bare) = namespaced(s, &plugin.name);
                add(self, s, bare);
            }
        }
        for (cmd, mut s) in self.command_files("", &root.join("commands"), 0) {
            s.name = format!("{}:{cmd}", plugin.name);
            add(self, s, vec![cmd]);
        }
        for p in self.list(&root.join("agents")) {
            let hidden = p
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if hidden || p.extension().is_none_or(|x| x != "md") {
                continue;
            }
            if let Some(mut d) = self.read(&p).and_then(|src| crate::agent::parse(&src)) {
                d.name = format!("{}:{}", plugin.name, d.name);
                d.tools = d
                    .tools
                    .map(|t| t.iter().map(|n| crate::agent::claude_tool(n)).collect());
                self.agents.push((owner, d));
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
            self.plugin(&d, &hint);
        }
    }

    fn plugin(&mut self, root: &Path, hint: &str) {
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
        self.components(&plugin, None);
    }

    /// The plugins Claude Code installed, from its `installed_plugins.json`;
    /// a project or local install counts only inside its project.
    fn installed(&mut self, file: &Path, dir: &Path) {
        let Some(text) = self.read(file) else {
            return;
        };
        let warn = |w: &mut Self, why: &str| w.warnings.push(format!("{}: {why}", file.display()));
        let Ok(v) = serde_json::from_str::<Value>(&text) else {
            warn(self, "not valid JSON; Claude Code plugins skipped");
            return;
        };
        let Some(plugins) = v.get("plugins").and_then(Value::as_object) else {
            warn(self, "no `plugins` object; Claude Code plugins skipped");
            return;
        };
        for (key, entry) in plugins {
            let entries = match entry {
                Value::Array(a) => a.iter().collect(),
                one => vec![one],
            };
            let path = entries.iter().find_map(|e| {
                let local = e.get("projectPath").and_then(Value::as_str);
                if local.is_some_and(|p| !dir.starts_with(p)) {
                    return None;
                }
                e.get("installPath")?.as_str().map(PathBuf::from)
            });
            match path {
                Some(p) => self.plugin(&p, key.split('@').next().unwrap_or(key)),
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
    let prefix = format!("{}:", plugin.to_lowercase());
    let local = |n: &str| match n.to_lowercase().starts_with(&prefix) {
        true => n[prefix.len()..].to_owned(),
        false => n.to_owned(),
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
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The `skill` tool: its description is a short instruction and the listing
/// of the skills the model may load, one line each. Descriptions (with
/// `when_to_use`, capped at 1,536 characters) are kept in order while the
/// listing stays within `budget` characters; later skills keep only their
/// names.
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
    let mut left = budget.saturating_sub(
        d.len()
            + items
                .iter()
                .map(|(n, _)| "\n- ".len() + n.len())
                .sum::<usize>(),
    );
    let mut full = true;
    for (name, text) in &items {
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

/// Sets `key = on` in the `[skills]` table of `file`, keeping every other
/// byte as written.
pub fn persist(file: &Path, key: &str, on: bool) -> Result<(), String> {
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
    let line = format!("{key} = {on}");
    let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
    match lines
        .iter()
        .position(|l| header(l).as_deref() == Some("skills"))
    {
        Some(a) => {
            let b = (a + 1..lines.len())
                .find(|&i| header(&lines[i]).is_some())
                .unwrap_or(lines.len());
            let own = |l: &str| {
                l.trim_start()
                    .strip_prefix(key)
                    .is_some_and(|r| r.trim_start().starts_with('='))
            };
            match (a + 1..b).find(|&i| own(&lines[i])) {
                Some(i) => lines[i] = line,
                None => lines.insert(a + 1, line),
            }
        }
        None => {
            if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                lines.push(String::new());
            }
            lines.push("[skills]".to_owned());
            lines.push(line);
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    let parsed: toml::Table =
        toml::from_str(&out).map_err(|e| format!("{}: {e}", file.display()))?;
    if parsed
        .get("skills")
        .and_then(|s| s.get(key))
        .and_then(toml::Value::as_bool)
        != Some(on)
    {
        return Err(format!("{}: edit [skills] by hand", file.display()));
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
        persist(&file, "model", true)?;
        persist(&file, "enabled", false)?;
        let got = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
        assert_eq!(
            got,
            "# mine\nmodel = \"a/b\"  # keep\n\n[skills]\nenabled = false\n# note\nmodel = true\n\n[tui]\nx = 1\n"
        );
        let fresh = dir.path().join("new.toml");
        persist(&fresh, "model", true)?;
        assert_eq!(
            std::fs::read_to_string(&fresh).map_err(|e| e.to_string())?,
            "[skills]\nmodel = true\n"
        );
        std::fs::write(&file, "skills = { model = true }\n").map_err(|e| e.to_string())?;
        assert!(persist(&file, "model", false).is_err());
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
