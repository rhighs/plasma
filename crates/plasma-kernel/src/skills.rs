//! The skills a running kernel offers: the built-in ones, then each enabled
//! capsule's, indexed per project root; and the `[skills]` settings.

use std::path::Path;

use crate::capsule::Scope;
use crate::skill::{self, Skill};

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

/// Finds the capsule skills for a directory, given the built-in names a
/// project capsule may not take.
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

/// Built-in skills first; a capsule skill of the same name is skipped.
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
                .push(format!("`{}` is a built-in skill; skipped", s.name));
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
    fn builtins_parse_and_win_over_a_capsule_of_the_same_name() {
        let idx = build(Path::new("/x"), none);
        let names: Vec<&str> = idx.skills.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["review", "init"]);
        assert_eq!(idx.origins, [Origin::Builtin, Origin::Builtin]);
        assert_eq!(idx.warnings, ["`review` is a built-in skill; skipped"]);
        let r = idx.find("review").map(|s| s.args.clone());
        assert_eq!(r, Some(Some("[commit|branch|pr]".to_owned())));
        assert!(commands("review", "", &idx.skills).is_ok_and(|c| c.is_empty()));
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
