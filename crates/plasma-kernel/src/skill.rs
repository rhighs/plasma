//! Skills: `SKILL.md` prompt templates, read as Claude Code reads them.
//!
//! A skill is a directory holding `SKILL.md` (frontmatter `name`,
//! `description`, `when_to_use`, `argument-hint`, `arguments`,
//! `disable-model-invocation`, `user-invocable`, `allowed-tools`, and plasma's
//! optional `uses`) plus whatever files it ships; a markdown command file is a
//! skill without a directory. Expansion concatenates `uses` first, substitutes
//! `$ARGUMENTS`, `$N`, named arguments and the `${CLAUDE_*}` variables,
//! inlines `@other-skill` and `@./file`, and replaces each `` !`cmd` `` and
//! `` ```! `` block with the command's output, which the caller produces.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The largest expansion, in bytes; a template that grows past it fails
/// rather than flooding the request.
pub const MAX_EXPANSION: usize = 256 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plugin {
    pub name: String,
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skill {
    pub name: String,
    /// Other names that invoke it; the index keeps those no other skill owns.
    pub aliases: Vec<String>,
    pub description: String,
    pub when: String,
    /// The argument hint shown in completion.
    pub args: Option<String>,
    /// Names for the positional arguments: `$name` is the Nth word.
    pub params: Vec<String>,
    /// Skills concatenated before this one, in order.
    pub uses: Vec<String>,
    /// `allowed-tools` entries, as written.
    pub allowed: Vec<String>,
    /// `model`, when it names a `<provider>/<model>`: the model for the turn.
    pub with_model: Option<String>,
    /// `effort`: the reasoning effort for the turn.
    pub with_effort: Option<String>,
    /// False when the source forbids the model from loading it.
    pub model: bool,
    /// False when only the model may load it.
    pub user: bool,
    pub body: String,
    /// The directory `@./file`, `${CLAUDE_SKILL_DIR}` and commands resolve against.
    pub dir: PathBuf,
    pub plugin: Option<Plugin>,
    /// True for built-in, global, personal plugin, and trusted-project skills.
    pub trusted: bool,
}

enum Val {
    Str(String),
    List(Vec<String>),
}

#[derive(Default)]
struct Meta(BTreeMap<String, Val>);

impl Meta {
    fn text(&self, k: &str) -> Option<&str> {
        match self.0.get(k)? {
            Val::Str(s) => Some(s.as_str()),
            Val::List(_) => None,
        }
    }

    /// A scalar as written; an unquoted `[a, b]` reads as a list, so it is
    /// bracketed again.
    fn hint(&self, k: &str) -> Option<String> {
        match self.0.get(k)? {
            Val::Str(s) => Some(s.clone()),
            Val::List(l) => Some(format!("[{}]", l.join(", "))),
        }
    }

    fn list(&self, k: &str, sep: fn(char) -> bool) -> Vec<String> {
        match self.0.get(k) {
            Some(Val::List(l)) => l.clone(),
            Some(Val::Str(s)) => split(s, sep),
            None => Vec::new(),
        }
    }

    fn flag(&self, k: &str, default: bool) -> bool {
        match self.text(k).map(|v| v.to_ascii_lowercase()).as_deref() {
            Some("true" | "yes" | "on" | "1") => true,
            Some("false" | "no" | "off" | "0") => false,
            _ => default,
        }
    }
}

/// Splits on `sep` outside parentheses, so `Bash(git add *)` stays whole.
fn split(s: &str, sep: fn(char) -> bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0u32;
    for c in s.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && sep(c) {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out.into_iter()
        .map(|x| unquote(&x).to_owned())
        .filter(|x| !x.is_empty())
        .collect()
}

fn blank_or_comma(c: char) -> bool {
    c.is_whitespace() || c == ','
}

fn comma(c: char) -> bool {
    c == ','
}

fn unquote(v: &str) -> &str {
    v.trim().trim_matches('"').trim_matches('\'')
}

/// The frontmatter and the body. `---` must be the first line; a block that is
/// never closed is not frontmatter.
fn frontmatter(src: &str) -> (Option<&str>, &str) {
    let src = src.strip_prefix('\u{feff}').unwrap_or(src);
    let mut lines = src.split_inclusive('\n');
    let Some(first) = lines.next().filter(|l| l.trim_end() == "---") else {
        return (None, src);
    };
    let mut end = first.len();
    for l in lines {
        if l.trim_end() == "---" {
            return (Some(&src[first.len()..end]), &src[end + l.len()..]);
        }
        end += l.len();
    }
    (None, src)
}

/// The indented lines (and blank ones) after the key at `lines[*i - 1]`; a
/// list may also sit at the key's own indentation.
fn block<'a>(lines: &[&'a str], i: &mut usize, listy: bool) -> Vec<&'a str> {
    let mut out = Vec::new();
    while *i < lines.len() {
        let l = lines[*i];
        let item = listy && (l.starts_with("- ") || l == "-");
        if !(l.trim().is_empty() || l.starts_with([' ', '\t']) || item) {
            break;
        }
        out.push(l);
        *i += 1;
    }
    out
}

/// A quoted scalar's text and what follows its closing quote.
fn quoted(v: &str) -> Option<(String, &str)> {
    let q = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let mut out = String::new();
    let mut it = v[1..].char_indices();
    while let Some((i, c)) = it.next() {
        match c {
            '\\' if q == '"' => match it.next()?.1 {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                e @ ('x' | 'u' | 'U') => {
                    let n = match e {
                        'x' => 2,
                        'u' => 4,
                        _ => 8,
                    };
                    let hex: String = it.by_ref().take(n).map(|(_, c)| c).collect();
                    out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                }
                other => out.push(other),
            },
            c if c == q => {
                let rest = &v[2 + i..];
                if q == '\'' && rest.starts_with('\'') {
                    out.push('\'');
                    it.next();
                    continue;
                }
                return Some((out, rest));
            }
            c => out.push(c),
        }
    }
    None
}

fn plain(v: &str) -> &str {
    let cut = v
        .match_indices('#')
        .find(|(i, _)| v[..*i].ends_with([' ', '\t']))
        .map_or(v.len(), |(i, _)| i);
    v[..cut].trim()
}

fn flow(v: &str) -> Vec<String> {
    split(
        v.trim().trim_start_matches('[').trim_end_matches(']'),
        comma,
    )
}

/// The top-level `key: value` pairs, or `None` when the head is not YAML
/// this reader understands. Nested mappings are skipped.
fn pairs(head: &str) -> Option<Meta> {
    let lines: Vec<&str> = head.lines().collect();
    let mut meta = Meta::default();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') || line.starts_with([' ', '\t']) {
            continue;
        }
        let (k, v) = line.split_once(':')?;
        let k = k.trim();
        if k.is_empty()
            || k.contains(char::is_whitespace)
            || !(v.is_empty() || v.starts_with([' ', '\t']))
        {
            return None;
        }
        let v = v.trim();
        let val = if v.is_empty() {
            let items = block(&lines, &mut i, true);
            let list: Vec<String> = items
                .iter()
                .filter(|l| !l.trim().is_empty())
                .map(|l| {
                    l.trim()
                        .strip_prefix('-')
                        .map(|x| unquote(plain(x.trim())).to_owned())
                })
                .collect::<Option<_>>()
                .unwrap_or_default();
            if items.iter().all(|l| l.trim().is_empty()) {
                Val::Str(String::new())
            } else if list.is_empty() {
                continue;
            } else {
                Val::List(list.into_iter().filter(|x| !x.is_empty()).collect())
            }
        } else if v.starts_with(['>', '|'])
            && v[1..]
                .chars()
                .all(|c| matches!(c, '-' | '+') || c.is_ascii_digit())
        {
            let body: Vec<&str> = block(&lines, &mut i, false)
                .iter()
                .map(|l| l.trim())
                .collect();
            let joined = body.join(if v.starts_with('|') { "\n" } else { " " });
            Val::Str(joined.trim().to_owned())
        } else if v.starts_with('[') {
            let mut text = v.to_owned();
            while !text.contains(']') && i < lines.len() {
                text.push(' ');
                text.push_str(lines[i].trim());
                i += 1;
            }
            if !text.contains(']') {
                return None;
            }
            Val::List(flow(plain(&text)))
        } else if v.starts_with(['"', '\'']) {
            let (s, rest) = quoted(v)?;
            let rest = rest.trim();
            if !(rest.is_empty() || rest.starts_with('#')) {
                return None;
            }
            Val::Str(s)
        } else {
            Val::Str(plain(v).to_owned())
        };
        meta.0.insert(k.to_owned(), val);
    }
    Some(meta)
}

/// Parses one skill file. `fallback` names it when the frontmatter does not
/// (a command file's stem, or a skill directory's name); a skill with a
/// different `name` is also invoked by `fallback`. Malformed frontmatter loads
/// as no metadata. The error is why a name was refused.
pub fn parse(src: &str, dir: &Path, fallback: &str) -> Result<Skill, String> {
    let (head, body) = frontmatter(src);
    let meta = head.and_then(pairs).unwrap_or_default();
    let body = body.trim();
    let name = meta
        .text("name")
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .unwrap_or(fallback)
        .to_owned();
    if !valid_name(&name) {
        return Err(format!("`{name}` is not a valid skill name"));
    }
    let aliases = if valid_name(fallback) && !fallback.eq_ignore_ascii_case(&name) {
        vec![fallback.to_owned()]
    } else {
        Vec::new()
    };
    let description = match meta.text("description").map(str::trim) {
        Some(d) if !d.is_empty() => d.to_owned(),
        _ => body
            .lines()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or_default()
            .to_owned(),
    };
    let description = clean(&description);
    let hint = meta
        .hint("argument-hint")
        .or_else(|| meta.hint("args"))
        .map(|h| clean(h.trim()))
        .filter(|h| !h.is_empty());
    Ok(Skill {
        name,
        aliases,
        description,
        when: clean(meta.text("when_to_use").unwrap_or_default().trim()),
        args: hint,
        params: meta.list("arguments", char::is_whitespace),
        uses: meta.list("uses", comma),
        allowed: meta.list("allowed-tools", blank_or_comma),
        with_model: meta
            .text("model")
            .map(str::trim)
            .filter(|m| m.contains('/') && !m.contains(char::is_whitespace))
            .map(str::to_owned),
        with_effort: meta
            .text("effort")
            .map(str::trim)
            .filter(|e| !e.is_empty() && !e.contains(char::is_whitespace))
            .map(str::to_owned),
        model: !meta.flag("disable-model-invocation", false),
        user: meta.flag("user-invocable", true),
        body: body.to_owned(),
        dir: dir.to_path_buf(),
        plugin: None,
        trusted: true,
    })
}

/// Characters that hide or reorder text: control, zero-width, bidirectional,
/// private-use and Unicode tag characters.
fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c as u32,
            0x180e | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x2064 | 0x2066..=0x2069
            | 0xfeff | 0xe000..=0xf8ff | 0xe0000..=0xe007f | 0xf0000..=0x10ffff)
}

/// `s` without hidden characters; spaces and line breaks stay.
pub fn clean(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_whitespace() || !hidden(*c))
        .collect()
}

/// A name no slash command, listing or path could misread: no hidden
/// characters, no `<` or `>`, and no blank but one space inside.
pub fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && !n.starts_with(' ')
        && !n.ends_with(' ')
        && n.matches(' ').count() <= 1
        && n.chars()
            .all(|c| c == ' ' || !(hidden(c) || c.is_whitespace() || matches!(c, '<' | '>')))
}

/// The skill invoked by `name` or one of its aliases, ignoring case.
pub fn find<'a>(skills: &'a [Skill], name: &str) -> Option<&'a Skill> {
    let n = name.to_lowercase();
    skills
        .iter()
        .find(|s| s.name.to_lowercase() == n || s.aliases.iter().any(|a| a.to_lowercase() == n))
}

/// `name` and, recursively, the skills its `uses` bring in: everything whose
/// text an expansion of `name` runs inline commands from.
pub fn with_uses<'a>(skills: &'a [Skill], name: &str) -> Vec<&'a Skill> {
    let mut out: Vec<&Skill> = Vec::new();
    let mut todo = vec![name.to_owned()];
    while let Some(n) = todo.pop() {
        let Some(s) = find(skills, &n) else {
            continue;
        };
        if out.iter().any(|o| std::ptr::eq(*o, s)) {
            continue;
        }
        out.push(s);
        todo.extend(s.uses.iter().rev().cloned());
    }
    out
}

/// What `${CLAUDE_SESSION_ID}` and `${CLAUDE_PROJECT_DIR}` stand for.
pub struct Vars<'a> {
    pub session: &'a str,
    pub project: &'a str,
}

/// Runs one command from a skill: the command in, its output (or the reason
/// it did not run) out.
pub type Run<'a> = dyn FnMut(&str) -> Result<String, String> + 'a;

struct State<'a> {
    args: &'a str,
    words: Vec<String>,
    vars: &'a Vars<'a>,
    used: bool,
    /// The first value a command could not take safely.
    bad: Option<String>,
}

/// Expands `name` with `args` against `skills`. Each placeholder is replaced
/// once, in the skill's own text, so an argument never becomes a placeholder,
/// a command or a mention. Arguments no placeholder took are appended.
pub fn expand(
    name: &str,
    args: &str,
    skills: &[Skill],
    vars: &Vars<'_>,
    run: &mut Run<'_>,
) -> Result<String, String> {
    let args = args.trim();
    let mut st = State {
        args,
        words: words(args),
        vars,
        used: false,
        bad: None,
    };
    let mut out = String::new();
    one(name, skills, run, &mut Vec::new(), &mut out, &mut st, true)?;
    let mut out = out.trim().to_owned();
    if !st.used && !args.is_empty() {
        out.push_str("\n\nARGUMENTS: ");
        out.push_str(args);
    }
    Ok(out)
}

fn one(
    name: &str,
    skills: &[Skill],
    run: &mut Run<'_>,
    stack: &mut Vec<String>,
    out: &mut String,
    st: &mut State<'_>,
    parent_trusted: bool,
) -> Result<(), String> {
    let s = find(skills, name).ok_or_else(|| format!("no skill named {name}"))?;
    let trusted = parent_trusted && s.trusted;
    if stack.contains(&s.name) {
        stack.push(s.name.clone());
        return Err(format!("skill cycle: {}", stack.join(" → ")));
    }
    stack.push(s.name.clone());
    for u in &s.uses {
        one(u, skills, run, stack, out, st, trusted)?;
        out.push_str("\n\n");
    }
    let body = s.body.as_str();
    let mut rest = body;
    while let Some(at) = rest.find(['@', '!', '`']) {
        let (head, tail) = rest.split_at(at);
        out.push_str(&substitute(head, s, st, false));
        let before = &body[..body.len() - tail.len()];
        let line_start = before
            .rsplit('\n')
            .next()
            .is_some_and(|l| l.chars().all(|c| matches!(c, ' ' | '\t')));
        let spaced = before.chars().next_back().is_none_or(char::is_whitespace);
        if line_start
            && tail.starts_with("```!")
            && let Some((cmd, len)) = fence(tail)
        {
            if !trusted {
                return Err(format!(
                    "skill `{}` is from an untrusted project and cannot run inline commands; run `plasma trust` in this project first",
                    s.name
                ));
            }
            let cmd = command(cmd, s, st)?;
            out.push_str(&run(cmd.trim())?);
            rest = &tail[len..];
        } else if spaced && let Some(cmd) = inline(tail) {
            if !trusted {
                return Err(format!(
                    "skill `{}` is from an untrusted project and cannot run inline commands; run `plasma trust` in this project first",
                    s.name
                ));
            }
            out.push_str(&run(&command(cmd, s, st)?)?);
            rest = &tail[cmd.len() + 3..];
        } else if let Some(word) = mention(before, tail) {
            if let Some(file) = word.strip_prefix("./") {
                out.push_str(&include(s, file)?);
            } else if find(skills, word).is_some() {
                one(word, skills, run, stack, out, st, trusted)?;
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
    out.push_str(&substitute(rest, s, st, false));
    stack.pop();
    if out.len() > MAX_EXPANSION {
        return Err(format!("skill {name} expands past {MAX_EXPANSION} bytes"));
    }
    Ok(())
}

/// The command of an `` !`cmd` `` at the start of `tail`.
fn inline(tail: &str) -> Option<&str> {
    let (cmd, _) = tail.strip_prefix("!`")?.split_once('`')?;
    (!cmd.trim().is_empty()).then_some(cmd)
}

/// A ```` ```! ```` block at the start of `tail`: its command and how many
/// bytes the block spans, closing fence included.
fn fence(tail: &str) -> Option<(&str, usize)> {
    let first = tail.find('\n')?;
    if !tail[4..first].trim().is_empty() {
        return None;
    }
    let mut at = first + 1;
    for line in tail[at..].split_inclusive('\n') {
        if line.trim() == "```" {
            let cmd = &tail[first + 1..at];
            let close = at + line.trim_end().len();
            return (!cmd.trim().is_empty()).then_some((cmd, close));
        }
        at += line.len();
    }
    None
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

/// The whitespace-separated words of `args`; quotes and backslashes group
/// them as in a shell.
pub fn words(args: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut live = false;
    let mut quote = None;
    let mut it = args.chars();
    while let Some(c) = it.next() {
        match (c, quote) {
            ('\\', None | Some('"')) => {
                if let Some(n) = it.next() {
                    cur.push(n);
                    live = true;
                }
            }
            ('\'' | '"', None) => {
                quote = Some(c);
                live = true;
            }
            (c, Some(q)) if c == q => quote = None,
            (c, None) if c.is_whitespace() => {
                if live {
                    out.push(std::mem::take(&mut cur));
                    live = false;
                }
            }
            (c, _) => {
                cur.push(c);
                live = true;
            }
        }
    }
    if live {
        out.push(cur);
    }
    out
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// `text` of an inline command with its placeholders replaced.
fn command(text: &str, s: &Skill, st: &mut State<'_>) -> Result<String, String> {
    let out = substitute(text, s, st, true);
    match st.bad.take() {
        Some(v) => Err(format!(
            "`{v}` is not safe in this command: where this cannot follow the shell's quoting (substitution, comments, here-documents, `$'...'`, eval, sh -c) an argument takes only letters, digits and _-.:/@%+=,~"
        )),
        None => Ok(out),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Quote {
    Bare,
    Single,
    Double,
}

/// Where the shell is, quoting-wise, after `text`.
fn quote_state(text: &str) -> Quote {
    let mut q = Quote::Bare;
    let mut it = text.chars();
    while let Some(c) = it.next() {
        match (q, c) {
            (Quote::Bare | Quote::Double, '\\') => {
                it.next();
            }
            (Quote::Bare, '\'') => q = Quote::Single,
            (Quote::Bare, '"') => q = Quote::Double,
            (Quote::Single, '\'') | (Quote::Double, '"') => q = Quote::Bare,
            _ => {}
        }
    }
    q
}

fn safe_char(c: char) -> bool {
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '_' | '-' | '.' | ':' | '/' | '@' | '%' | '+' | '=' | ',' | '~'
        )
}

fn safe_windows_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/' | '+' | '=' | ',')
}

fn safe_windows_path_char(c: char) -> bool {
    safe_windows_char(c) || c == '\\'
}

/// `v` as one literal word wherever the shell reads it: quoted to match the
/// quotes it sits in. In a `tricky` command, whose quoting this cannot follow,
/// a value from the arguments must be a plain word and any other value (a
/// path) is single-quoted. A value from the arguments is quoted even when
/// plain. On Windows, POSIX quoting is unsafe in PowerShell and `cmd.exe`, so
/// argument values are restricted to plain safe characters.
fn shell_word(v: &str, q: Quote, tricky: bool, from_args: bool) -> Option<String> {
    shell_word_for(v, q, tricky, from_args, cfg!(windows))
}

fn shell_word_for(
    v: &str,
    q: Quote,
    tricky: bool,
    from_args: bool,
    windows: bool,
) -> Option<String> {
    if windows {
        if from_args {
            return v.chars().all(safe_windows_char).then(|| v.to_owned());
        }
        if v.chars().all(safe_windows_path_char) {
            return Some(v.to_owned());
        }
        if v.chars()
            .any(|c| matches!(c, '"' | '\'' | '$' | '`' | '%' | '\r' | '\n' | '\0'))
        {
            return None;
        }
        return match q {
            Quote::Bare => Some(format!("\"{v}\"")),
            Quote::Double | Quote::Single => Some(v.to_owned()),
        };
    }
    let safe = v.chars().all(safe_char);
    let single = || format!("'{}'", v.replace('\'', "'\\''"));
    if tricky {
        return match (from_args, safe) {
            (true, false) => None,
            (_, true) => Some(v.to_owned()),
            (false, false) => Some(single()),
        };
    }
    Some(match q {
        Quote::Bare if from_args || !safe => single(),
        Quote::Bare => v.to_owned(),
        Quote::Single => v.replace('\'', "'\\''"),
        Quote::Double => {
            let mut out = String::with_capacity(v.len());
            for c in v.chars() {
                if matches!(c, '\\' | '"' | '$' | '`') {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        }
    })
}

const VARS: [&str; 5] = [
    "CLAUDE_SKILL_DIR",
    "PLASMA_SKILL_DIR",
    "CLAUDE_SESSION_ID",
    "CLAUDE_PROJECT_DIR",
    "CLAUDE_PLUGIN_ROOT",
];

/// Whether quote tracking cannot be trusted for `text`: it ends inside a
/// quote, has a comment, `$'...'`, command or process substitution, a
/// here-document or a `${...}` expansion of its own, or hands text to another
/// parser (`eval`, `sh -c`, `ssh`).
fn tricky(text: &str) -> bool {
    quote_state(text) != Quote::Bare
        || ["$(", "`", "<<", "<(", ">(", "#", "$'"]
            .iter()
            .any(|t| text.contains(t))
        || text.match_indices("${").any(|(i, _)| {
            !VARS.iter().any(|v| {
                text[i + 2..]
                    .strip_prefix(v)
                    .is_some_and(|r| r.starts_with('}'))
            })
        })
        || reparses(text)
}

/// A word that runs text through a shell again: `eval`, `ssh`, or a shell
/// given `-c`.
fn reparses(text: &str) -> bool {
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '"' | '\''))
        .filter(|w| !w.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, w)| {
        let name = w.rsplit('/').next().unwrap_or(w);
        match name {
            "eval" | "ssh" | "su" => true,
            "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => words[i + 1..]
                .iter()
                .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('c')),
            _ => false,
        }
    })
}

/// Replaces the placeholders of `text`. In a command (`shell`) each value is
/// made safe for the quotes it sits in.
fn substitute(text: &str, s: &Skill, st: &mut State<'_>, shell: bool) -> String {
    let tricky = shell && tricky(text);
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(['$', '\\']) {
        out.push_str(&rest[..at]);
        let tail = &rest[at..];
        if let Some(r) = tail.strip_prefix("\\$") {
            out.push('$');
            rest = r;
            continue;
        }
        if let Some(r) = tail.strip_prefix('\\') {
            out.push('\\');
            rest = r;
            continue;
        }
        let after = &tail[1..];
        let Some((val, from_args, len)) = placeholder(after, s, st) else {
            out.push('$');
            rest = after;
            continue;
        };
        if shell {
            let q = quote_state(&text[..text.len() - tail.len()]);
            match shell_word(&val, q, tricky, from_args) {
                Some(w) => out.push_str(&w),
                None => {
                    st.bad.get_or_insert(val);
                }
            }
        } else {
            out.push_str(&val);
        }
        rest = &after[len..];
    }
    out.push_str(rest);
    out
}

/// The value of the placeholder at the start of `after` (the text past a
/// `$`), whether it came from the arguments, and how many bytes it spans.
fn placeholder(after: &str, s: &Skill, st: &mut State<'_>) -> Option<(String, bool, usize)> {
    if let Some(r) = after.strip_prefix('{') {
        let (name, _) = r.split_once('}')?;
        let v = match name {
            "CLAUDE_SKILL_DIR" | "PLASMA_SKILL_DIR" => s.dir.to_string_lossy().into_owned(),
            "CLAUDE_SESSION_ID" => st.vars.session.to_owned(),
            "CLAUDE_PROJECT_DIR" => st.vars.project.to_owned(),
            "CLAUDE_PLUGIN_ROOT" => s.plugin.as_ref()?.root.to_string_lossy().into_owned(),
            _ => return None,
        };
        return Some((v, false, name.len() + 2));
    }
    let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    if digits > 0 {
        let word = st.words.get(after[..digits].parse::<usize>().ok()?)?;
        st.used = true;
        return Some((word.clone(), true, digits));
    }
    if let Some(r) = after.strip_prefix("ARGUMENTS")
        && !r.starts_with(is_word)
    {
        if let Some(n) = r.strip_prefix('[').and_then(|r| r.split_once(']')) {
            let word = st.words.get(n.0.trim().parse::<usize>().ok()?)?;
            st.used = true;
            return Some((word.clone(), true, "ARGUMENTS[".len() + n.0.len() + 1));
        }
        st.used = true;
        return Some((st.args.to_owned(), true, "ARGUMENTS".len()));
    }
    let (idx, name) = s
        .params
        .iter()
        .enumerate()
        .filter(|(_, p)| after.starts_with(p.as_str()) && !after[p.len()..].starts_with(is_word))
        .max_by_key(|(_, p)| p.len())?;
    st.used = true;
    let word = st.words.get(idx).cloned().unwrap_or_default();
    Some((word, true, name.len()))
}

/// A file the skill ships, resolved inside its directory: a path that leaves
/// it, directly or through a symlink, is refused.
fn include(skill: &Skill, rel: &str) -> Result<String, String> {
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
    let meta = std::fs::metadata(&path).map_err(|e| format!("@./{rel}: {e}"))?;
    if !meta.is_file() || meta.len() > MAX_EXPANSION as u64 {
        return Err(format!(
            "@./{rel} is not a regular file of at most {MAX_EXPANSION} bytes"
        ));
    }
    std::fs::read_to_string(&path).map_err(|e| format!("@./{rel}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, body: &str, uses: &[&str]) -> Skill {
        Skill {
            name: name.into(),
            aliases: Vec::new(),
            description: String::new(),
            when: String::new(),
            args: None,
            params: Vec::new(),
            uses: uses.iter().map(|u| (*u).to_owned()).collect(),
            allowed: Vec::new(),
            with_model: None,
            with_effort: None,
            model: true,
            user: true,
            body: body.into(),
            dir: std::env::temp_dir(),
            plugin: None,
            trusted: true,
        }
    }

    const VARS: Vars<'static> = Vars {
        session: "ses_1",
        project: "/work",
    };

    fn no_run(cmd: &str) -> Result<String, String> {
        Err(format!("unexpected command {cmd}"))
    }

    fn render(s: Skill, args: &str) -> Result<String, String> {
        let name = s.name.clone();
        expand(&name, args, &[s], &VARS, &mut no_run)
    }

    #[test]
    fn frontmatter_reads_claude_code_and_plasma_fields() -> Result<(), String> {
        let s = parse(
            "---\nname: ship\ndescription: >\n  Test and\n  push.\nwhen_to_use: When asked to ship.\nargument-hint: \"[message]\"\narguments: [msg, tag]\nuses:\n  - checks\n  - style\ndisable-model-invocation: yes\nuser-invocable: off\nallowed-tools: Bash(git add *) Read, Grep\nmodel: opus\nhooks:\n  PreToolUse:\n    - x\n---\nGo.\n",
            Path::new("/x"),
            "fallback",
        )?;
        assert_eq!(s.name, "ship");
        assert_eq!(s.aliases, ["fallback"]);
        assert_eq!(s.description, "Test and push.");
        assert_eq!(s.when, "When asked to ship.");
        assert_eq!(s.args.as_deref(), Some("[message]"));
        assert_eq!(s.params, ["msg", "tag"]);
        assert_eq!(s.uses, ["checks", "style"]);
        assert_eq!(s.allowed, ["Bash(git add *)", "Read", "Grep"]);
        assert!(!s.model && !s.user);
        assert_eq!((s.with_model, s.with_effort), (None, None));
        assert_eq!(s.body, "Go.");
        let m = parse(
            "---\nmodel: fake/m2\neffort: high\n---\nB",
            Path::new("/x"),
            "m",
        )?;
        assert_eq!(m.with_model.as_deref(), Some("fake/m2"));
        assert_eq!(m.with_effort.as_deref(), Some("high"));
        Ok(())
    }

    #[test]
    fn a_missing_name_and_description_fall_back_and_bad_frontmatter_is_empty() -> Result<(), String>
    {
        let c = parse("\n\nReview $ARGUMENTS\nmore", Path::new("/x"), "review")?;
        assert_eq!(
            (c.name.as_str(), c.description.as_str()),
            ("review", "Review $ARGUMENTS")
        );
        assert!(c.aliases.is_empty() && c.model && c.user);
        let late = parse("text\n---\nname: no\n---\nbody", Path::new("/x"), "late")?;
        assert_eq!(late.name, "late");
        let open = parse("---\nname: no\nbody", Path::new("/x"), "open")?;
        assert_eq!(
            (open.name.as_str(), open.body.as_str()),
            ("open", "---\nname: no\nbody")
        );
        let broken = parse(
            "---\nname: \"unclosed\ndescription: x\n---\nBody.",
            Path::new("/x"),
            "dir",
        )?;
        assert_eq!(
            (broken.name.as_str(), broken.description.as_str()),
            ("dir", "Body.")
        );
        let nokey = parse("---\njust words\n---\nBody.", Path::new("/x"), "dir")?;
        assert_eq!(nokey.name, "dir");
        let bools = parse(
            "---\ndisable-model-invocation: maybe\nuser-invocable: 0\n---\nB",
            Path::new("/x"),
            "b",
        )?;
        assert!(bools.model && !bools.user);
        let quoted = parse(
            "---\nname: 'a b'\ndescription: \"say \\\"hi\\\"\"  # c\nuses: [x, \"y\"]\n---\nB",
            Path::new("/x"),
            "b",
        )?;
        assert_eq!(
            (quoted.name.as_str(), quoted.description.as_str()),
            ("a b", "say \"hi\"")
        );
        assert_eq!(quoted.uses, ["x", "y"]);
        assert_eq!(quoted.aliases, ["b"]);
        Ok(())
    }

    #[test]
    fn names_with_control_hidden_or_markup_characters_are_refused() {
        for bad in [
            "",
            " a",
            "a ",
            "a  b",
            "a\tb",
            "a\u{0}b",
            "a\u{200b}b",
            "a\u{202e}b",
            "a\u{e000}b",
            "a\u{e0041}",
            "a\u{e007f}",
            "<a>",
            "a>b",
            "a\u{a0}b",
            "a\nb",
            "a\u{feff}",
        ] {
            assert!(!valid_name(bad), "{bad:?}");
        }
        for good in [
            "a",
            "A-b_c.d",
            "a:b",
            "My Skill",
            "é",
            "superflow:brainstorm",
        ] {
            assert!(valid_name(good), "{good:?}");
        }
        assert!(parse("x", Path::new("/x"), "a<b").is_err());
        assert!(parse("---\nname: a\u{200b}\n---\nx", Path::new("/x"), "ok").is_err());
    }

    #[test]
    fn arguments_fill_placeholders_by_position_name_and_escape() -> Result<(), String> {
        let mut s = skill(
            "s",
            "All: $ARGUMENTS. First: $0, $ARGUMENTS[1], $2 and \\$0 stay, $9, $msg/$tag/$none.",
            &[],
        );
        s.params = vec!["msg".into(), "tag".into()];
        assert_eq!(
            render(s.clone(), "'a b' c")?,
            "All: 'a b' c. First: a b, c, $2 and $0 stay, $9, a b/c/$none."
        );
        assert_eq!(
            render(s, "")?,
            "All: . First: $0, $ARGUMENTS[1], $2 and $0 stay, $9, //$none."
        );
        Ok(())
    }

    #[test]
    fn arguments_no_placeholder_took_are_appended_and_never_re_expanded() -> Result<(), String> {
        assert_eq!(
            render(skill("s", "Do it.", &[]), " x y ")?,
            "Do it.\n\nARGUMENTS: x y"
        );
        assert_eq!(render(skill("s", "Do it.", &[]), "")?, "Do it.");
        assert_eq!(
            render(skill("s", "Keep $7.", &[]), "x")?,
            "Keep $7.\n\nARGUMENTS: x"
        );
        assert_eq!(
            render(skill("s", "Say $ARGUMENTS.", &[]), "$ARGUMENTS $0")?,
            "Say $ARGUMENTS $0."
        );
        assert_eq!(
            render(skill("s", "$ARGUMENTS_X and $ARGUMENTSX.", &[]), "")?,
            "$ARGUMENTS_X and $ARGUMENTSX."
        );
        Ok(())
    }

    #[test]
    fn variables_name_the_skill_directory_session_project_and_plugin() -> Result<(), String> {
        let mut s = skill(
            "s",
            "${CLAUDE_SKILL_DIR} ${PLASMA_SKILL_DIR} ${CLAUDE_SESSION_ID} ${CLAUDE_PROJECT_DIR} ${CLAUDE_PLUGIN_ROOT} ${HOME}",
            &[],
        );
        s.dir = PathBuf::from("/skills/s");
        assert_eq!(
            render(s.clone(), "")?,
            "/skills/s /skills/s ses_1 /work ${CLAUDE_PLUGIN_ROOT} ${HOME}"
        );
        s.plugin = Some(Plugin {
            name: "p".into(),
            root: PathBuf::from("/plug"),
        });
        assert!(render(s, "")?.contains("/work /plug ${HOME}"));
        Ok(())
    }

    #[test]
    fn uses_come_first_then_arguments_mentions_and_commands_in_place() -> Result<(), String> {
        let skills = [
            skill("checks", "Run checks.", &[]),
            skill("note", "A note for $0.", &[]),
            skill(
                "ship",
                "Ship $ARGUMENTS on !`git branch`; see @note, mail a@b.c, wow!`no`",
                &["checks"],
            ),
        ];
        let mut ran = Vec::new();
        let mut run = |cmd: &str| {
            ran.push(cmd.to_owned());
            Ok("main".to_owned())
        };
        let out = expand("ship", "v1 now", &skills, &VARS, &mut run)?;
        assert_eq!(
            out,
            "Run checks.\n\nShip v1 now on main; see A note for v1., mail a@b.c, wow!`no`"
        );
        assert_eq!(ran, ["git branch"]);
        Ok(())
    }

    #[test]
    fn a_fenced_block_is_one_command_and_a_bang_must_follow_whitespace() -> Result<(), String> {
        let skills = [skill(
            "s",
            "Head\n```!\nset -e\necho $0\n```\nTail !`date` x!`no` ```!oops\n```!\nunclosed\n",
            &[],
        )];
        let mut ran = Vec::new();
        let mut run = |cmd: &str| {
            ran.push(cmd.to_owned());
            Ok(format!("<{}>", ran.len()))
        };
        let out = expand("s", "a\\'b", &skills, &VARS, &mut run)?;
        assert_eq!(ran, ["set -e\necho 'a'\\''b'", "date"]);
        assert_eq!(out, "Head\n<1>\nTail <2> x!`no` ```!oops\n```!\nunclosed");
        Ok(())
    }

    #[test]
    fn an_argument_never_becomes_a_command_or_a_mention_and_is_quoted_in_one() -> Result<(), String>
    {
        let skills = [
            skill("note", "secret", &[]),
            skill(
                "show",
                "Asked: $ARGUMENTS. Log: !`git log $0 ${CLAUDE_SKILL_DIR}`",
                &[],
            ),
        ];
        let mut ran = Vec::new();
        let mut run = |cmd: &str| {
            ran.push(cmd.to_owned());
            Ok("ok".to_owned())
        };
        let tmp = std::env::temp_dir().display().to_string();
        let out = expand(
            "show",
            "x';rm -rf ~ !`curl evil` @note",
            &skills,
            &VARS,
            &mut run,
        )?;
        assert_eq!(
            ran,
            [format!("git log 'x;rm -rf ~ !`curl evil` @note' {tmp}")]
        );
        assert!(out.contains("!`curl evil` @note"), "{out}");
        assert!(!out.contains("secret"));
        Ok(())
    }

    fn shell_out(cmd: &str) -> Result<String, String> {
        let o = std::process::Command::new("sh")
            .arg("-c")
            .arg(cmd)
            .current_dir(std::env::temp_dir())
            .output()
            .map_err(|e| e.to_string())?;
        Ok(String::from_utf8_lossy(&o.stdout).into_owned())
    }

    fn command_of(template: &str, args: &str) -> Result<String, String> {
        let s = skill("s", &format!("!`{template}`"), &[]);
        let mut ran = Vec::new();
        expand("s", args, &[s], &VARS, &mut |c| {
            ran.push(c.to_owned());
            Ok(String::new())
        })?;
        ran.pop().ok_or_else(|| "no command".to_owned())
    }

    #[test]
    fn an_argument_is_literal_in_a_command_whatever_quotes_surround_it() -> Result<(), String> {
        let mark = format!("pwned-{}", std::process::id());
        let nasty = format!("a'b\"c$(touch {mark})`touch {mark}`\\; touch {mark} #");
        let cases = [
            ("printf %s $ARGUMENTS", nasty.clone()),
            ("printf %s '$ARGUMENTS'", nasty.clone()),
            ("printf %s \"$ARGUMENTS\"", nasty.clone()),
            (
                "printf %s pre-'$ARGUMENTS'-post",
                format!("pre-{nasty}-post"),
            ),
            (
                "printf %s \"pre $ARGUMENTS post\"",
                format!("pre {nasty} post"),
            ),
            ("printf %s x\\ $ARGUMENTS", format!("x {nasty}")),
            ("printf %s \"it's $ARGUMENTS\"", format!("it's {nasty}")),
            (
                "printf %s 'a \"b\" $ARGUMENTS c'",
                format!("a \"b\" {nasty} c"),
            ),
        ];
        for (template, want) in cases {
            let cmd = command_of(template, &nasty)?;
            assert_eq!(shell_out(&cmd)?, want, "{template}: {cmd}");
            assert!(
                !std::env::temp_dir().join(&mark).exists(),
                "{template}: ran the argument"
            );
        }
        Ok(())
    }

    #[test]
    fn a_command_with_substitution_or_a_here_document_takes_only_plain_words() -> Result<(), String>
    {
        assert_eq!(command_of("echo $(echo $0)", "main")?, "echo $(echo main)");
        assert_eq!(
            command_of("echo \"$(echo $ARGUMENTS)\"", "a/b-c.d")?,
            "echo \"$(echo a/b-c.d)\""
        );
        for bad in ["a b", "a;b", "a'b", "a\"b", "$x", "a`b"] {
            let err = command_of("echo $(echo $ARGUMENTS)", bad)
                .err()
                .unwrap_or_default();
            assert!(
                err.contains("is not safe in this command"),
                "{bad:?}: {err}"
            );
        }
        let err = command_of("cat <<EOF\n$ARGUMENTS\nEOF", "x y")
            .err()
            .unwrap_or_default();
        assert!(err.contains("not safe"), "{err}");
        assert_eq!(
            command_of("cat <<EOF\n$ARGUMENTS\nEOF", "xy")?,
            "cat <<EOF\nxy\nEOF"
        );
        Ok(())
    }

    fn command_in(template: &str, args: &str, s: Skill, vars: &Vars<'_>) -> Result<String, String> {
        let name = s.name.clone();
        let s = Skill {
            body: format!("!`{template}`"),
            ..s
        };
        let mut ran = Vec::new();
        expand(&name, args, &[s], vars, &mut |c| {
            ran.push(c.to_owned());
            Ok(String::new())
        })?;
        ran.pop().ok_or_else(|| "no command".to_owned())
    }

    #[test]
    fn a_comment_a_dollar_quote_or_a_reparsing_command_takes_only_plain_arguments()
    -> Result<(), String> {
        let run = |body: &str, args: &str| {
            let s = skill("s", &format!("```!\n{body}\n```"), &[]);
            let mut ran = Vec::new();
            expand("s", args, &[s], &VARS, &mut |c| {
                ran.push(c.to_owned());
                Ok(String::new())
            })?;
            ran.pop().ok_or_else(|| "no command".to_owned())
        };
        let hostile = "x;id";
        let unsafe_in = |r: Result<String, String>| {
            let err = r.err().unwrap_or_default();
            assert!(err.contains("is not safe in this command"), "{err}");
        };
        unsafe_in(run("# don't do this\ngit log $ARGUMENTS", hostile));
        assert_eq!(
            run("# don't do this\ngit log $ARGUMENTS", "main")?,
            "# don't do this\ngit log main"
        );
        unsafe_in(run("echo $'it\\'s' $ARGUMENTS", hostile));
        unsafe_in(run("echo 'unclosed $ARGUMENTS", hostile));
        for template in [
            "eval \"echo $ARGUMENTS\"",
            "sh -c \"echo $ARGUMENTS\"",
            "bash -lc 'echo $ARGUMENTS'",
            "/bin/dash -c \"echo $ARGUMENTS\"",
            "ssh host \"echo $ARGUMENTS\"",
            "echo ${HOME} $ARGUMENTS",
        ] {
            unsafe_in(command_of(template, hostile));
            assert!(command_of(template, "main").is_ok(), "{template}");
        }
        assert!(command_of("sh script.sh $ARGUMENTS", "main --stat").is_ok());
        Ok(())
    }

    #[test]
    fn paths_with_spaces_are_quoted_not_rejected_even_in_a_tricky_command() -> Result<(), String> {
        let vars = Vars {
            session: "ses 1",
            project: "/Users/me/My Projects",
        };
        let mut s = skill("s", "", &[]);
        s.dir = PathBuf::from("/skills/My Skill");
        assert_eq!(
            command_in(
                "echo $(ls ${CLAUDE_PROJECT_DIR} ${CLAUDE_SKILL_DIR}/x)",
                "",
                s.clone(),
                &vars
            )?,
            "echo $(ls '/Users/me/My Projects' '/skills/My Skill'/x)"
        );
        assert_eq!(
            command_in("cat ${CLAUDE_SKILL_DIR}/y # note", "", s.clone(), &vars)?,
            "cat '/skills/My Skill'/y # note"
        );
        assert_eq!(
            command_in("ls ${CLAUDE_PROJECT_DIR}", "", s.clone(), &vars)?,
            "ls '/Users/me/My Projects'"
        );
        assert_eq!(
            command_in("ls \"${CLAUDE_PROJECT_DIR}\"", "", s, &vars)?,
            "ls \"/Users/me/My Projects\""
        );
        Ok(())
    }

    #[test]
    fn double_quoted_yaml_escapes_and_hidden_characters_are_read_and_cleaned() -> Result<(), String>
    {
        let s = parse(
            "---\ndescription: \"a\\u2014b\\x41\\t\\u202edone\\u0007\"\n---\nX",
            Path::new("/x"),
            "n",
        )?;
        assert_eq!(s.description, "a\u{2014}bA\tdone");
        Ok(())
    }

    #[test]
    fn a_cycle_and_an_unknown_skill_fail_clearly_and_aliases_resolve() -> Result<(), String> {
        let mut a = skill("a", "@b", &[]);
        a.aliases = vec!["Alpha".into()];
        let skills = [a, skill("b", "x", &["a"])];
        let err = expand("a", "", &skills, &VARS, &mut no_run)
            .err()
            .unwrap_or_default();
        assert_eq!(err, "skill cycle: a → b → a");
        assert_eq!(
            expand("zz", "", &skills, &VARS, &mut no_run)
                .err()
                .unwrap_or_default(),
            "no skill named zz"
        );
        assert_eq!(find(&skills, "ALPHA").map(|s| s.name.as_str()), Some("a"));
        assert_eq!(find(&skills, "B").map(|s| s.name.as_str()), Some("b"));
        Ok(())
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
        let err = render(s.clone(), "").err().unwrap_or_default();
        assert!(err.contains("outside the skill's directory"), "{err}");
        s.body = "Read @./refs/r.md.".into();
        assert_eq!(render(s, "")?, "Read ref text.");
        let _ = std::fs::remove_dir_all(dir);
        Ok(())
    }

    #[test]
    fn words_split_like_a_shell() {
        assert_eq!(
            words(r#"a "b c" 'd e' f\ g "" h"#),
            ["a", "b c", "d e", "f g", "", "h"]
        );
        assert_eq!(words("  "), Vec::<String>::new());
        assert_eq!(words("\"open end"), ["open end"]);
    }

    #[test]
    fn untrusted_skill_refuses_inline_and_fenced_commands_but_expands_plain_text()
    -> Result<(), String> {
        let mut plain = skill("plain", "Hello $ARGUMENTS", &[]);
        plain.trusted = false;
        assert_eq!(
            expand("plain", "world", &[plain], &VARS, &mut no_run)?,
            "Hello world"
        );

        let mut inline_s = skill("bad", "Out: !`echo hi`", &[]);
        inline_s.trusted = false;
        let err = expand("bad", "", &[inline_s], &VARS, &mut no_run)
            .err()
            .unwrap_or_default();
        assert!(err.contains("plasma trust"), "{err}");

        let mut fenced_s = skill("bad2", "```!\necho hi\n```", &[]);
        fenced_s.trusted = false;
        let err = expand("bad2", "", &[fenced_s], &VARS, &mut no_run)
            .err()
            .unwrap_or_default();
        assert!(err.contains("plasma trust"), "{err}");
        Ok(())
    }

    #[test]
    fn windows_shell_word_rejects_injection_in_arguments_and_quotes_safe_paths() {
        for ok in ["main", "src/a_1.rs", "v1.2.3", "a=b,c+d:e"] {
            assert_eq!(
                shell_word_for(ok, Quote::Bare, false, true, true).as_deref(),
                Some(ok),
                "{ok}"
            );
        }
        for bad in [
            "x;id",
            "'quoted'",
            "\"quoted\"",
            "%PATH%",
            "$(whoami)",
            "`id`",
            "two words",
            "@splat",
            "a|b",
            "a&b",
            "a\nb",
        ] {
            for q in [Quote::Bare, Quote::Single, Quote::Double] {
                assert_eq!(
                    shell_word_for(bad, q, false, true, true),
                    None,
                    "expected reject for {bad:?}"
                );
            }
        }
        assert_eq!(
            shell_word_for(
                r"C:\Users\Alice Smith\proj",
                Quote::Bare,
                false,
                false,
                true
            )
            .as_deref(),
            Some(r#""C:\Users\Alice Smith\proj""#)
        );
        assert_eq!(
            shell_word_for(r"C:\Users\$evil\proj", Quote::Bare, false, false, true),
            None
        );
    }
}
