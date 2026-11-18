//! Built-in, user and approved project skills.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::skill::{self, Skill};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    Global,
    Project,
}

const BUILTIN: [(&str, &str); 2] = [
    ("review", include_str!("builtin/review.md")),
    ("init", include_str!("builtin/init.md")),
];

/// How many skill names the `skill` tool's description lists.
const LISTED: usize = 50;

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
            model: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Builtin,
    Global,
    Project,
}

impl Origin {
    /// The `Skill.ListEntry` scope.
    pub fn scope(self) -> &'static str {
        match self {
            Self::Builtin => "bundled",
            Self::Global => "user",
            Self::Project => "project",
        }
    }
}

pub type Load = fn(&Path, &[&str]) -> (Vec<(Scope, Skill)>, Vec<String>);

#[derive(Debug, Default)]
pub struct Index {
    pub skills: Vec<Skill>,
    /// Parallel to `skills`.
    pub origins: Vec<Origin>,
    pub warnings: Vec<String>,
}

impl Index {
    pub fn find(&self, name: &str) -> Option<&Skill> {
        self.skills.iter().find(|s| s.name == name)
    }

    /// The skills the model may load.
    pub fn for_model(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().filter(|s| s.model)
    }
}

fn builtins() -> Vec<Skill> {
    BUILTIN
        .iter()
        .filter_map(|(name, src)| skill::parse(src, Path::new(""), name))
        .collect()
}

pub(crate) fn discover(dir: &Path, _: &[&str]) -> (Vec<(Scope, Skill)>, Vec<String>) {
    let Some(home) = crate::prompt::global() else {
        return Default::default();
    };
    let mut found = installed(&home.join("skills"));
    if let Ok(root) = dir.canonicalize() {
        let project = crate::prompt::root(&root).join(".plasma").join("skills");
        let approvals = approvals(&home.join("skill-approvals.toml")).unwrap_or_default();
        found.extend(approved_project(&project, &approvals));
    }
    (found, Vec::new())
}

fn approved_project(project: &Path, approvals: &BTreeMap<String, String>) -> Vec<(Scope, Skill)> {
    folders(project)
        .into_iter()
        .filter_map(|folder| {
            let expected = approvals.get(folder.to_str()?)?;
            let (skill, actual) = project_skill(&folder).ok()?;
            (expected == &actual).then_some((Scope::Project, skill))
        })
        .collect()
}

fn folders(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    paths
}

fn installed(dir: &Path) -> Vec<(Scope, Skill)> {
    folders(dir)
        .into_iter()
        .filter_map(|path| {
            let name = path.file_name()?.to_str()?;
            let source = std::fs::read_to_string(path.join("SKILL.md")).ok()?;
            skill::parse(&source, &path, name).map(|s| (Scope::Global, s))
        })
        .collect()
}

fn approvals(file: &Path) -> Result<BTreeMap<String, String>, String> {
    match std::fs::read_to_string(file) {
        Ok(data) => toml::from_str(&data).map_err(|e| e.to_string()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn approve(cwd: &Path, name: &str) -> Result<(), String> {
    if !matches!(Path::new(name).components().collect::<Vec<_>>().as_slice(), [Component::Normal(n)] if *n == name)
    {
        return Err("expected one skill folder name".into());
    }
    let cwd = cwd.canonicalize().map_err(|e| e.to_string())?;
    let folder = crate::prompt::root(&cwd)
        .join(".plasma")
        .join("skills")
        .join(name);
    let (_, hash) = project_skill(&folder)?;
    let file = crate::prompt::global()
        .ok_or("HOME is not set")?
        .join("skill-approvals.toml");
    let mut approved = approvals(&file)?;
    approved.insert(
        folder.to_str().ok_or("invalid skill path")?.to_owned(),
        hash,
    );
    let text = toml::to_string(&approved).map_err(|e| e.to_string())?;
    crate::mcpcfg::save(&file, &text)
}

fn project_skill(folder: &Path) -> Result<(Skill, String), String> {
    let absolute = folder.canonicalize().map_err(|e| e.to_string())?;
    if absolute != folder {
        return Err(format!(
            "{}: project skill paths cannot use symlinks",
            folder.display()
        ));
    }
    let mut files = BTreeMap::new();
    let mut budget = 50 * 1024 * 1024;
    read_files(folder, folder, 0, &mut files, &mut budget)?;
    let source = files.get(Path::new("SKILL.md")).ok_or("missing SKILL.md")?;
    let source = std::str::from_utf8(source).map_err(|e| e.to_string())?;
    let name = folder
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid folder name")?;
    let mut skill = skill::parse(source, folder, name).ok_or("invalid SKILL.md")?;
    let mut hash = Sha256::new();
    for (path, bytes) in &files {
        hash.update(path.as_os_str().as_encoded_bytes());
        hash.update([0]);
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    skill.files = Some(std::sync::Arc::new(files));
    let digest = format!("{:x}", hash.finalize());
    Ok((skill, digest))
}

fn read_files(
    root: &Path,
    dir: &Path,
    depth: usize,
    files: &mut BTreeMap<PathBuf, Vec<u8>>,
    budget: &mut u64,
) -> Result<(), String> {
    if depth > 12 {
        return Err("skill folder is nested too deeply".into());
    }
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let entry = entry.map_err(|e| e.to_string())?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|e| e.to_string())?;
        if kind.is_dir() {
            read_files(root, &path, depth + 1, files, budget)?;
        } else if kind.is_file() {
            let mut bytes = Vec::new();
            std::fs::File::open(&path)
                .map_err(|e| e.to_string())?
                .take(*budget + 1)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() as u64 > *budget || files.len() >= 10_000 {
                return Err("skill folder is too large".into());
            }
            *budget -= bytes.len() as u64;
            let relative = path.strip_prefix(root).map_err(|e| e.to_string())?;
            files.insert(relative.to_owned(), bytes);
        } else {
            return Err(format!(
                "{}: only regular files and directories are allowed",
                path.display()
            ));
        }
    }
    Ok(())
}

/// Built-in skills first; a skill of the same name is skipped.
pub fn build(dir: &Path, load: Load) -> Index {
    let mut idx = Index::default();
    for s in builtins() {
        idx.skills.push(s);
        idx.origins.push(Origin::Builtin);
    }
    let names: Vec<&str> = BUILTIN.iter().map(|(n, _)| *n).collect();
    let (found, warnings) = load(dir, &names);
    idx.warnings = warnings;
    for (scope, s) in found {
        if idx.find(&s.name).is_some() {
            idx.warnings
                .push(format!("`{}` is already registered; skipped", s.name));
            continue;
        }
        idx.skills.push(s);
        idx.origins.push(match scope {
            Scope::Global => Origin::Global,
            Scope::Project => Origin::Project,
        });
    }
    idx
}

/// The `` !`cmd` `` lines `name` runs, in order, arguments substituted.
pub fn commands(name: &str, args: &str, skills: &[Skill]) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    skill::expand(name, args, skills, &mut |c, _| {
        out.push(c.to_owned());
        Ok(String::new())
    })?;
    Ok(out)
}

/// Expands `name` with each command replaced by its output from `outs`, in
/// the order [`commands`] listed them.
pub fn fill(name: &str, args: &str, skills: &[Skill], outs: Vec<String>) -> Result<String, String> {
    let mut it = outs.into_iter();
    skill::expand(name, args, skills, &mut |c, _| {
        it.next().ok_or_else(|| format!("!`{c}` has no output"))
    })
}

/// The `skill` tool: its description names the skills, the first
/// [`LISTED`] of them.
pub fn spec<'a>(names: impl ExactSizeIterator<Item = &'a str>) -> (String, serde_json::Value) {
    let n = names.len();
    let mut d =
        "Load a skill: instructions for a task. Use one when the task matches its name. Skills: "
            .to_owned();
    d.push_str(&names.take(LISTED).collect::<Vec<_>>().join(", "));
    if n > LISTED {
        d.push_str(&format!(" …and {} more", n - LISTED));
    }
    d.push('.');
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

    fn none(_: &Path, _: &[&str]) -> (Vec<(Scope, Skill)>, Vec<String>) {
        let s = skill::parse("Mine.", Path::new("/x"), "review");
        (
            s.into_iter().map(|s| (Scope::Global, s)).collect(),
            Vec::new(),
        )
    }

    #[test]
    fn builtins_parse_and_win_over_a_skill_of_the_same_name() {
        let idx = build(Path::new("/x"), none);
        let names: Vec<&str> = idx.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["review", "init"]);
        assert_eq!(idx.origins, [Origin::Builtin, Origin::Builtin]);
        assert_eq!(idx.warnings, ["`review` is already registered; skipped"]);
        let r = idx.find("review").map(|s| s.args.clone());
        assert_eq!(r, Some(Some("[commit|branch|pr]".to_owned())));
        assert!(commands("review", "", &idx.skills).is_ok_and(|c| c.is_empty()));
    }

    #[test]
    fn installed_folders_expose_the_skill_name_and_bundle_directory() -> std::io::Result<()> {
        let root = tempfile::tempdir()?;
        let bundle = root.path().join("bundle");
        std::fs::create_dir(&bundle)?;
        std::fs::write(
            bundle.join("SKILL.md"),
            "---\nname: sf:brainstorm\n---\nExplore $ARGUMENTS.",
        )?;
        std::fs::write(root.path().join("not-a-skill.md"), "Ignored")?;
        let found = installed(root.path());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.name, "sf:brainstorm");
        assert_eq!(found[0].1.dir, bundle);
        let skills: Vec<_> = found.into_iter().map(|(_, skill)| skill).collect();
        assert_eq!(
            fill("sf:brainstorm", "skills", &skills, Vec::new()).as_deref(),
            Ok("Explore skills.")
        );
        Ok(())
    }

    #[test]
    fn project_bundle_requires_approval_and_a_file_change_invalidates_it() -> Result<(), String> {
        let temp = tempfile::tempdir().map_err(|e| e.to_string())?;
        let root = temp.path().canonicalize().map_err(|e| e.to_string())?;
        let bundle = root.join("project-skill");
        std::fs::create_dir(&bundle).map_err(|e| e.to_string())?;
        std::fs::write(bundle.join("SKILL.md"), "@./guide.md").map_err(|e| e.to_string())?;
        let guide = bundle.join("guide.md");
        std::fs::write(&guide, "approved").map_err(|e| e.to_string())?;
        let mut approved = BTreeMap::new();
        assert!(approved_project(&root, &approved).is_empty());
        approved.insert(
            bundle.to_str().ok_or("invalid skill path")?.into(),
            project_skill(&bundle)?.1,
        );
        let loaded: Vec<_> = approved_project(&root, &approved)
            .into_iter()
            .map(|(_, skill)| skill)
            .collect();
        assert_eq!(fill("project-skill", "", &loaded, vec![])?, "approved");
        std::fs::write(&guide, "changed").map_err(|e| e.to_string())?;
        assert!(approved_project(&root, &approved).is_empty());
        assert_eq!(fill("project-skill", "", &loaded, vec![])?, "approved");
        std::fs::write(bundle.join("SKILL.md"), "!`printf blocked`").map_err(|e| e.to_string())?;
        let (skill, _) = project_skill(&bundle)?;
        assert!(commands("project-skill", "", &[skill]).is_err());
        Ok(())
    }

    #[test]
    fn the_tool_lists_fifty_names_then_counts_the_rest() {
        let names: Vec<String> = (0..60).map(|i| format!("s{i}")).collect();
        let (d, _) = spec(names.iter().map(String::as_str));
        assert!(d.contains("s49 …and 10 more."), "{d}");
        assert!(!d.contains("s50"));
    }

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
}
