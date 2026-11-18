//! Skills: `SKILL.md` prompt templates, read as other harnesses write them.
//!
//! A skill is a directory holding `SKILL.md` (frontmatter `name`,
//! `description`, and plasma's optional `args` and `uses`) plus whatever files
//! it ships; a single markdown command file is a skill without a directory.
//! Expansion concatenates `uses` first, substitutes `$ARGUMENTS` and `$1…$n`,
//! inlines `@other-skill` and `@./file`, and replaces each `` !`cmd` `` with
//! the command's output, which the caller produces.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

/// The largest expansion, in bytes; a template that grows past it fails
/// rather than flooding the request.
pub const MAX_EXPANSION: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    pub description: String,
    /// The argument hint shown in completion.
    pub args: Option<String>,
    /// Skills concatenated before this one, in order.
    pub uses: Vec<String>,
    /// False when the source forbids the model from loading it.
    pub model: bool,
    pub body: String,
    /// The directory `@./file` and commands resolve against.
    pub dir: PathBuf,
    pub(crate) files: Option<Arc<BTreeMap<PathBuf, Vec<u8>>>>,
}

/// Parses one skill file. `fallback` names it when the frontmatter does not
/// (a command file's stem, or a skill directory's name).
pub fn parse(src: &str, dir: &Path, fallback: &str) -> Option<Skill> {
    let (head, body) = match src.strip_prefix("---") {
        Some(rest) => match rest.split_once("\n---") {
            Some((h, b)) => (h, b.trim_start_matches(|c| c != '\n').trim()),
            None => return None,
        },
        None => ("", src.trim()),
    };
    let mut s = Skill {
        name: String::new(),
        description: String::new(),
        args: None,
        uses: Vec::new(),
        model: true,
        body: body.to_owned(),
        dir: dir.to_path_buf(),
        files: None,
    };
    let lines: Vec<&str> = head.lines().collect();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        if line.starts_with([' ', '\t']) {
            continue;
        }
        let v = v.trim();
        let block = |i: &mut usize| {
            let mut out = Vec::new();
            while *i < lines.len() && (lines[*i].starts_with([' ', '\t']) || lines[*i].is_empty()) {
                out.push(lines[*i].trim());
                *i += 1;
            }
            out
        };
        match k.trim() {
            "name" => unquote(v).clone_into(&mut s.name),
            "description" if matches!(v, ">" | "|" | ">-" | "|-") => {
                s.description = block(&mut i).join(if v.starts_with('|') { "\n" } else { " " });
                s.description = s.description.trim().to_owned();
            }
            "description" => unquote(v).clone_into(&mut s.description),
            "args" | "argument-hint" => {
                s.args = Some(unquote(v).to_owned()).filter(|a| !a.is_empty())
            }
            "uses" if v.is_empty() => {
                s.uses = block(&mut i)
                    .into_iter()
                    .filter_map(|l| l.strip_prefix('-'))
                    .map(|l| unquote(l.trim()).to_owned())
                    .filter(|l| !l.is_empty())
                    .collect();
            }
            "uses" => {
                s.uses = v
                    .trim_matches(['[', ']'])
                    .split(',')
                    .map(|u| unquote(u.trim()).to_owned())
                    .filter(|u| !u.is_empty())
                    .collect();
            }
            "disable-model-invocation" => s.model = unquote(v) != "true",
            _ => {}
        }
    }
    if s.name.is_empty() {
        fallback.clone_into(&mut s.name);
    }
    valid_name(&s.name).then_some(s)
}

fn unquote(v: &str) -> &str {
    v.trim().trim_matches('"').trim_matches('\'')
}

/// Lowercase letters, digits, `-`, `_`, `.` and `:`, starting with a letter or
/// digit; nothing a path or a slash command could misread.
pub fn valid_name(n: &str) -> bool {
    n.len() <= 64
        && n.chars()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && n.chars().all(|c| {
            c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_' | '.' | ':')
        })
}

/// The skills in `dir`: each subdirectory with a `SKILL.md`, then each
/// `*.md` command file. Sorted by name; the first of two with one name wins.
pub fn load(dir: &Path) -> Vec<Skill> {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    let mut out: Vec<Skill> = Vec::new();
    for p in entries {
        let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or_default();
        let found = if p.is_dir() {
            std::fs::read_to_string(p.join("SKILL.md"))
                .ok()
                .and_then(|src| parse(&src, &p, stem))
        } else if p.extension().is_some_and(|x| x == "md") {
            std::fs::read_to_string(&p)
                .ok()
                .and_then(|src| parse(&src, dir, stem))
        } else {
            None
        };
        if let Some(s) = found
            && !out.iter().any(|o| o.name == s.name)
        {
            out.push(s);
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Runs one `` !`cmd` `` from a skill: the command and the skill directory in,
/// its output (or the reason it did not run) out.
pub type Run<'a> = dyn FnMut(&str, &Path) -> Result<String, String> + 'a;

/// Expands `name` with `args` against `skills`.
pub fn expand(
    name: &str,
    args: &str,
    skills: &[Skill],
    run: &mut Run<'_>,
) -> Result<String, String> {
    let mut out = String::new();
    one(name, args, skills, run, &mut Vec::new(), &mut out)?;
    Ok(out.trim().to_owned())
}

fn one(
    name: &str,
    args: &str,
    skills: &[Skill],
    run: &mut Run<'_>,
    stack: &mut Vec<String>,
    out: &mut String,
) -> Result<(), String> {
    if stack.iter().any(|s| s == name) {
        stack.push(name.to_owned());
        return Err(format!("skill cycle: {}", stack.join(" → ")));
    }
    let s = skills
        .iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("no skill named {name}"))?;
    stack.push(name.to_owned());
    for u in &s.uses {
        one(u, args, skills, run, stack, out)?;
        out.push_str("\n\n");
    }
    // Commands and mentions are found in the skill's own text, before any
    // argument is substituted, so an argument can never become one.
    let mut rest = s.body.as_str();
    while let Some(at) = rest.find(['@', '!']) {
        out.push_str(&substitute(&rest[..at], args, false));
        let tail = &rest[at..];
        if let Some(cmd) = tail
            .strip_prefix("!`")
            .and_then(|t| t.split_once('`'))
            .map(|(c, _)| c)
        {
            if stack.iter().any(|name| {
                skills
                    .iter()
                    .any(|skill| &skill.name == name && skill.files.is_some())
            }) {
                return Err(format!(
                    "project skill {name} cannot run inline shell commands"
                ));
            }
            out.push_str(&run(&substitute(cmd, args, true), &s.dir)?);
            rest = &tail[cmd.len() + 3..];
        } else if let Some(word) = mention(&rest[..at], tail) {
            if let Some(file) = word.strip_prefix("./") {
                out.push_str(&include(s, file)?);
            } else if skills.iter().any(|x| x.name == word) {
                one(word, args, skills, run, stack, out)?;
            } else {
                out.push_str(&tail[..=word.len()]);
            }
            rest = &tail[word.len() + 1..];
        } else {
            out.push_str(&tail[..1]);
            rest = &tail[1..];
        }
        if out.len() > MAX_EXPANSION {
            return Err(format!("skill {name} expands past {MAX_EXPANSION} bytes"));
        }
    }
    out.push_str(&substitute(rest, args, false));
    stack.pop();
    if out.len() > MAX_EXPANSION {
        return Err(format!("skill {name} expands past {MAX_EXPANSION} bytes"));
    }
    Ok(())
}

/// The word after an `@` that starts a token: `@name` or `@./path`.
fn mention<'a>(before: &str, tail: &'a str) -> Option<&'a str> {
    if !tail.starts_with('@')
        || before
            .chars()
            .last()
            .is_some_and(|c| !c.is_whitespace() && c != '(')
    {
        return None;
    }
    let word = tail[1..]
        .split(|c: char| c.is_whitespace() || matches!(c, ')' | ',' | ';' | '`' | '"' | '\''))
        .next()?;
    let word = word.trim_end_matches(['.', ':']);
    (!word.is_empty()).then_some(word)
}

/// `$ARGUMENTS` is the whole argument string; `$1…$9` its whitespace-split
/// words. Inside a command each value is single-quoted for the shell.
fn substitute(text: &str, args: &str, shell: bool) -> String {
    let quote = |v: &str| {
        if shell {
            format!("'{}'", v.replace('\'', "'\\''"))
        } else {
            v.to_owned()
        }
    };
    let words: Vec<&str> = args.split_whitespace().collect();
    let mut out = text.replace("$ARGUMENTS", &quote(args.trim()));
    for n in (1..=9).rev() {
        let key = format!("${n}");
        if out.contains(&key) {
            out = out.replace(&key, &quote(words.get(n - 1).copied().unwrap_or("")));
        }
    }
    out
}

/// A file the skill ships, resolved inside its directory: a path that leaves
/// it, directly or through a symlink, is refused.
fn include(skill: &Skill, rel: &str) -> Result<String, String> {
    if let Some(files) = &skill.files {
        let mut path = PathBuf::new();
        for component in Path::new(rel).components() {
            match component {
                Component::Normal(name) => path.push(name),
                Component::CurDir => (),
                Component::ParentDir if path.pop() => (),
                _ => return Err(format!("@./{rel} is outside the skill's directory")),
            }
        }
        let bytes = files
            .get(&path)
            .ok_or_else(|| format!("@./{rel}: file not found"))?;
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|e| format!("@./{rel}: {e}"));
    }
    let root = skill
        .dir
        .canonicalize()
        .map_err(|e| format!("{}: {e}", skill.dir.display()))?;
    let path = root
        .join(rel)
        .canonicalize()
        .map_err(|e| format!("@./{rel}: {e}"))?;
    if !path.starts_with(&root) {
        return Err(format!("@./{rel} is outside the skill's directory"));
    }
    std::fs::read_to_string(&path).map_err(|e| format!("@./{rel}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, body: &str, uses: &[&str]) -> Skill {
        Skill {
            name: name.into(),
            description: String::new(),
            args: None,
            uses: uses.iter().map(|u| (*u).to_owned()).collect(),
            model: true,
            body: body.into(),
            dir: std::env::temp_dir(),
            files: None,
        }
    }

    fn no_run(cmd: &str, _: &Path) -> Result<String, String> {
        Err(format!("unexpected command {cmd}"))
    }

    #[test]
    fn frontmatter_reads_other_harnesses_and_plasma_fields() {
        let s = parse(
            "---\nname: ship\ndescription: >\n  Test and\n  push.\nargument-hint: \"[message]\"\nuses:\n  - checks\n  - style\ndisable-model-invocation: true\nallowed-tools: Bash\n---\nGo.\n",
            Path::new("/x"),
            "fallback",
        );
        let s = s.unwrap_or_else(|| skill("none", "", &[]));
        assert_eq!(s.name, "ship");
        assert_eq!(s.description, "Test and push.");
        assert_eq!(s.args.as_deref(), Some("[message]"));
        assert_eq!(s.uses, ["checks", "style"]);
        assert!(!s.model);
        assert_eq!(s.body, "Go.");
        let c = parse("Review $ARGUMENTS", Path::new("/x"), "review").map(|c| (c.name, c.body));
        assert_eq!(c, Some(("review".into(), "Review $ARGUMENTS".into())));
        assert!(parse("x", Path::new("/x"), "../evil").is_none());
    }

    #[test]
    fn uses_come_first_then_arguments_mentions_and_commands_in_place() -> Result<(), String> {
        let skills = [
            skill("checks", "Run checks.", &[]),
            skill("note", "A note for $1.", &[]),
            skill(
                "ship",
                "Ship $ARGUMENTS on !`git branch`; see @note, mail a@b.c",
                &["checks"],
            ),
        ];
        let mut ran = Vec::new();
        let mut run = |cmd: &str, _: &Path| {
            ran.push(cmd.to_owned());
            Ok("main".to_owned())
        };
        let out = expand("ship", "v1 now", &skills, &mut run)?;
        assert_eq!(
            out,
            "Run checks.\n\nShip v1 now on main; see A note for v1., mail a@b.c"
        );
        assert_eq!(ran, ["git branch"]);
        Ok(())
    }

    #[test]
    fn an_argument_never_becomes_a_command_or_a_mention_and_is_quoted_in_one() -> Result<(), String>
    {
        let skills = [
            skill("note", "secret", &[]),
            skill("show", "Asked: $ARGUMENTS. Log: !`git log $1`", &[]),
        ];
        let mut ran = Vec::new();
        let mut run = |cmd: &str, _: &Path| {
            ran.push(cmd.to_owned());
            Ok("ok".to_owned())
        };
        let out = expand("show", "x';rm -rf ~ !`curl evil` @note", &skills, &mut run)?;
        assert_eq!(ran, ["git log 'x'\\''\\;rm'".replace("\\;", ";")]);
        assert!(out.contains("!`curl evil` @note"), "{out}");
        assert!(!out.contains("secret"));
        Ok(())
    }

    #[test]
    fn a_cycle_and_an_unknown_skill_fail_clearly() {
        let skills = [skill("a", "@b", &[]), skill("b", "x", &["a"])];
        let err = expand("a", "", &skills, &mut no_run)
            .err()
            .unwrap_or_default();
        assert_eq!(err, "skill cycle: a → b → a");
        assert_eq!(
            expand("zz", "", &skills, &mut no_run)
                .err()
                .unwrap_or_default(),
            "no skill named zz"
        );
    }

    #[test]
    fn a_file_include_stays_inside_the_skill_directory() -> Result<(), String> {
        let dir = std::env::temp_dir().join(format!("plasma-skill-{}", std::process::id()));
        let inner = dir.join("s");
        std::fs::create_dir_all(inner.join("refs")).map_err(|e| e.to_string())?;
        std::fs::write(inner.join("refs/r.md"), "ref text").map_err(|e| e.to_string())?;
        std::fs::write(dir.join("secret"), "no").map_err(|e| e.to_string())?;
        let mut s = skill("s", "Read @./refs/r.md then @./../secret", &[]);
        s.dir = inner;
        let err = expand("s", "", &[s.clone()], &mut no_run)
            .err()
            .unwrap_or_default();
        assert!(err.contains("outside the skill's directory"), "{err}");
        s.body = "Read @./refs/r.md.".into();
        assert_eq!(expand("s", "", &[s], &mut no_run)?, "Read ref text.");
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }
}
