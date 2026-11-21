use std::borrow::Cow;
use std::ops::ControlFlow::{self, Break, Continue};

use crate::permission::Action;

pub(crate) const MAX_LEN: usize = 1 << 20;
const MAX_COST: usize = 1 << 22;
const MAX_STRIPS: usize = 64;
const MAX_DEPTH: usize = 4;
const REACH: usize = 8;
const FIND_REACH: usize = 32;

const KEYWORDS: [&str; 9] = [
    "!", "{", "if", "elif", "while", "until", "then", "do", "else",
];

/// Wrappers that run a string as a command.
const SHELLS: [&str; 9] = [
    "sh", "bash", "zsh", "dash", "ksh", "fish", "eval", "su", "watch",
];

/// Wrappers that run one of their own arguments as a command.
const WRAPPERS: [&str; 18] = [
    "time", "command", "exec", "builtin", "nohup", "sudo", "doas", "env", "timeout", "nice",
    "ionice", "setsid", "stdbuf", "xargs", "-exec", "-execdir", "-ok", "-okdir",
];

struct Scan<F> {
    test: F,
    left: usize,
    found: Option<Action>,
    over: bool,
}

/// The strictest answer `test` gives for any command `cmd` may run: each
/// chained part, that part with its leading assignments, redirects and
/// wrappers dropped, and the strings handed to a shell. A line too big or too
/// nested to scan within the budget gets `guard` instead of being skipped.
pub(crate) fn strictest(
    cmd: &str,
    test: impl FnMut(&str) -> Option<Action>,
    guard: Option<Action>,
) -> Option<Action> {
    let mut scan = Scan {
        test,
        left: MAX_COST,
        found: None,
        over: false,
    };
    if cmd.len() > MAX_LEN {
        scan.over = true;
    } else {
        let _ = scan.command(cmd, 0);
    }
    if scan.over {
        scan.found.max(guard)
    } else {
        scan.found
    }
}

impl<F: FnMut(&str) -> Option<Action>> Scan<F> {
    fn hit(&mut self, s: &str) -> ControlFlow<()> {
        let cost = s.len() + 64;
        if cost > self.left {
            return self.overflow();
        }
        self.left -= cost;
        self.found = self.found.max((self.test)(s));
        if self.found == Some(Action::Deny) {
            Break(())
        } else {
            Continue(())
        }
    }

    fn overflow(&mut self) -> ControlFlow<()> {
        self.over = true;
        Break(())
    }

    /// Both splits run because quote tracking can be wrong (`$'..'`, comments,
    /// heredocs) while the plain split is wrong only where a quote hides a
    /// separator.
    fn command(&mut self, cmd: &str, depth: usize) -> ControlFlow<()> {
        if depth > MAX_DEPTH {
            return self.overflow();
        }
        let tidy = tidy(cmd);
        for text in std::iter::once(cmd).chain(tidy.as_deref()) {
            split(text, false, |p| self.part(p, depth))?;
            if text.contains(['\'', '"', '\\']) {
                split(text, true, |p| self.part(p, depth))?;
            }
        }
        Continue(())
    }

    fn part(&mut self, part: &str, depth: usize) -> ControlFlow<()> {
        let mut rest = part.trim();
        let (mut reach, mut shell, mut args, mut target) = (0, false, false, false);
        let mut strips = 0;
        while !rest.is_empty() {
            let (word, tail) = split_word(rest);
            let name = name_of(word);
            let alt = (name != word && !is_assign(word) && !name.contains(char::is_whitespace))
                .then(|| format!("{name}{tail}"));
            for cmd in std::iter::once(rest).chain(alt.as_deref()) {
                self.hit(cmd)?;
                if args {
                    self.hit(&format!("{cmd} "))?;
                }
            }
            if target {
                target = false;
            } else if let Some(bare) = redirect(word) {
                target = bare;
            } else if let Some((n, sh)) = wrapper(&name) {
                (reach, shell, args) = (n, sh, name == "xargs");
            } else if !(is_assign(word) || KEYWORDS.contains(&&*name)) {
                if reach == 0 {
                    break;
                }
                reach -= 1;
                if shell && word.contains(['\'', '"', '\\']) {
                    self.command(&dequote(word), depth + 1)?;
                }
            }
            strips += 1;
            if strips > MAX_STRIPS {
                return self.overflow();
            }
            rest = tail.trim_start();
        }
        Continue(())
    }
}

fn wrapper(name: &str) -> Option<(usize, bool)> {
    if name == "find" {
        Some((FIND_REACH, false))
    } else if SHELLS.contains(&name) {
        Some((REACH, true))
    } else if WRAPPERS.contains(&name) {
        Some((REACH, false))
    } else {
        None
    }
}

/// Whether `word` is a redirect, and if so whether its target is the next word.
fn redirect(word: &str) -> Option<bool> {
    let w = word.trim_start_matches(|c: char| c.is_ascii_digit());
    let w = w.strip_prefix('&').unwrap_or(w);
    if !w.starts_with(['<', '>']) {
        return None;
    }
    let ops = w
        .bytes()
        .take_while(|b| matches!(b, b'<' | b'>' | b'|' | b'&'))
        .count();
    Some(ops == w.len())
}

/// Calls `f` with each part of `s` between `; & | ( ) \`` and newlines. An `&`
/// that belongs to a redirect (`2>&1`, `&>`) does not split. With `quoted`, a
/// separator inside quotes does not either, except `$(` and backticks inside
/// double quotes.
fn split(s: &str, quoted: bool, mut f: impl FnMut(&str) -> ControlFlow<()>) -> ControlFlow<()> {
    let mut start = 0;
    let mut quote = None;
    let mut esc = false;
    let mut prev = '\0';
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        let was = prev;
        prev = c;
        if esc {
            esc = false;
            continue;
        }
        let cut = match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                }
                false
            }
            Some(_) => match c {
                '\\' => {
                    esc = true;
                    false
                }
                '"' => {
                    quote = None;
                    false
                }
                '`' => true,
                '(' => was == '$',
                _ => false,
            },
            None => match c {
                '\\' if quoted => {
                    esc = true;
                    false
                }
                '\'' | '"' if quoted => {
                    quote = Some(c);
                    false
                }
                '&' => !(matches!(was, '>' | '<') || it.peek().is_some_and(|&(_, n)| n == '>')),
                ';' | '|' | '\n' | '(' | ')' | '`' => true,
                _ => false,
            },
        };
        if cut {
            f(&s[start..i])?;
            start = i + c.len_utf8();
        }
    }
    f(&s[start..])
}

/// `s` with line continuations removed and runs of blanks collapsed, if that
/// changes it, so `git \<newline> push` and `git  push` read as `git push`.
fn tidy(s: &str) -> Option<String> {
    if !(s.contains('\t') || s.contains("  ") || s.contains("\\\n")) {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    let mut blank = false;
    while let Some(c) = it.next() {
        if c == '\\' && it.peek() == Some(&'\n') {
            it.next();
            continue;
        }
        let sp = c == ' ' || c == '\t';
        if !(sp && blank) {
            out.push(if sp { ' ' } else { c });
        }
        blank = sp;
    }
    Some(out)
}

/// `word` as the shell reads it, quotes and escapes resolved.
fn dequote(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    let mut quote = None;
    let mut it = word.chars();
    while let Some(c) = it.next() {
        match (c, quote) {
            ('\\', None) => out.extend(it.next()),
            ('\\', Some('"')) => match it.next() {
                Some(n @ ('"' | '\\' | '$' | '`')) => out.push(n),
                Some(n) => {
                    out.push('\\');
                    out.push(n);
                }
                None => out.push('\\'),
            },
            ('$', None) if matches!(it.clone().next(), Some('\'' | '"')) => {}
            ('\'' | '"', None) => quote = Some(c),
            (_, Some(q)) if c == q => quote = None,
            _ => out.push(c),
        }
    }
    out
}

/// The command name `word` spells, without quotes, escapes or directory.
fn name_of(word: &str) -> Cow<'_, str> {
    let fold = cfg!(target_os = "macos") && word.contains(|c: char| c.is_ascii_uppercase());
    if !fold && !word.contains(['/', '\'', '"', '\\']) {
        return Cow::Borrowed(word);
    }
    let mut name = dequote(word);
    if let Some(i) = name.rfind('/') {
        name.drain(..=i);
    }
    if cfg!(target_os = "macos") {
        name.make_ascii_lowercase();
    }
    Cow::Owned(name)
}

fn is_assign(word: &str) -> bool {
    let Some((name, _)) = word.split_once('=') else {
        return false;
    };
    name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The first shell word of `s`, with a quoted value kept whole, and the rest.
fn split_word(s: &str) -> (&str, &str) {
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (c, quote) {
            ('\\', None | Some('"')) => escaped = true,
            ('\'' | '"', None) => quote = Some(c),
            (_, Some(q)) if c == q => quote = None,
            (_, None) if c.is_whitespace() => return s.split_at(i),
            _ => {}
        }
    }
    (s, "")
}
