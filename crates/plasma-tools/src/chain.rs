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
const SHELLS: [&str; 15] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "fish",
    "eval",
    "su",
    "watch",
    "pwsh",
    "powershell",
    "cmd",
    "iex",
    "invoke-expression",
    "wsl",
];

/// Wrappers that run one of their own arguments as a command.
const WRAPPERS: [&str; 23] = [
    "time",
    "command",
    "exec",
    "builtin",
    "nohup",
    "sudo",
    "doas",
    "env",
    "timeout",
    "nice",
    "ionice",
    "setsid",
    "stdbuf",
    "xargs",
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "call",
    "start",
    "start-process",
    "invoke-command",
    "icm",
];

/// Extensions Windows runs without being named.
const EXTS: [&str; 5] = [".exe", ".cmd", ".bat", ".com", ".ps1"];

struct Scan<F> {
    win: bool,
    test: F,
    left: usize,
    found: Option<Action>,
    over: bool,
}

/// The strictest answer `test` gives for any command `cmd` may run: each
/// chained part, that part with its leading assignments, redirects and
/// wrappers dropped, and the strings handed to a shell. A line too big or too
/// nested to scan within the budget gets `guard` instead of being skipped.
/// With `win`, the line is PowerShell or cmd: a backtick or `^` escapes,
/// `\` is a path separator, and names fold case and lose `.exe`.
pub(crate) fn strictest(
    cmd: &str,
    win: bool,
    test: impl FnMut(&str) -> Option<Action>,
    guard: Option<Action>,
) -> Option<Action> {
    let mut scan = Scan {
        win,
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
            let win = self.win;
            split(text, false, win, |p| self.part(p, depth))?;
            if has_quotes(text, win) {
                split(text, true, win, |p| self.part(p, depth))?;
            }
        }
        Continue(())
    }

    fn part(&mut self, part: &str, depth: usize) -> ControlFlow<()> {
        let mut rest = part.trim();
        let (mut reach, mut shell, mut args, mut target) = (0usize, false, false, false);
        let (mut env, mut env_split, mut after_opt) = (false, false, false);
        let mut strips = 0;
        while !rest.is_empty() {
            let (word, tail) = split_word(rest, self.win);
            let name = name_of(word, self.win);
            let mut alts: [Option<String>; 3] = [None, None, None];
            let mut n_alts = 0;
            if !is_assign(word) && !name.contains(char::is_whitespace) {
                if name != word {
                    alts[n_alts] = Some(format!("{name}{tail}"));
                    n_alts += 1;
                }
                if has_quotes(rest, self.win) {
                    let dq_tail = dequote_words(tail, self.win);
                    let push_alt = |alts: &mut [Option<String>; 3], n: &mut usize, cand: String| {
                        if cand != rest
                            && !alts[..*n]
                                .iter()
                                .any(|a| a.as_deref() == Some(cand.as_str()))
                        {
                            alts[*n] = Some(cand);
                            *n += 1;
                        }
                    };
                    let with_name = if dq_tail.is_empty() {
                        name.to_string()
                    } else {
                        format!("{name} {dq_tail}")
                    };
                    push_alt(&mut alts, &mut n_alts, with_name);
                    let dq_word = dequote(word, self.win);
                    if dq_word != name && !dq_word.contains(char::is_whitespace) {
                        let with_word = if dq_tail.is_empty() {
                            dq_word
                        } else {
                            format!("{dq_word} {dq_tail}")
                        };
                        push_alt(&mut alts, &mut n_alts, with_word);
                    }
                }
            }
            for cmd in
                std::iter::once(rest).chain(alts[..n_alts].iter().flatten().map(String::as_str))
            {
                self.hit(cmd)?;
                if args {
                    self.hit(&format!("{cmd} "))?;
                }
            }
            if target {
                target = false;
            } else if env_split {
                env_split = false;
                self.command(&dequote(word, self.win), depth + 1)?;
                reach = reach.saturating_sub(1);
            } else if let Some(bare) = redirect(word) {
                target = bare;
            } else if let Some((n, sh)) = wrapper(&name) {
                (reach, shell, args, env, after_opt) =
                    (n, sh, name == "xargs", name == "env", false);
            } else if !(is_assign(word) || KEYWORDS.contains(&&*name)) {
                if env && let Some(split_arg) = env_split_option(word, self.win) {
                    match split_arg {
                        EnvSplit::Next => env_split = true,
                        EnvSplit::Inline(cmd) => self.command(&cmd, depth + 1)?,
                    }
                    after_opt = false;
                } else if reach == 0 && !after_opt {
                    break;
                } else {
                    if is_option(word, self.win) {
                        let w = dequote(word, self.win);
                        after_opt = !matches!(w.as_str(), "--" | "-i" | "-0" | "-v");
                        if w == "--" {
                            env = false;
                        }
                    } else if after_opt {
                        after_opt = false;
                    } else {
                        reach -= 1;
                        env = false;
                    }
                    if shell && has_quotes(word, self.win) {
                        self.command(&dequote(word, self.win), depth + 1)?;
                    }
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

fn has_quotes(s: &str, win: bool) -> bool {
    s.contains(['\'', '"', '\\']) || (win && s.contains(['`', '^']))
}

fn dequote_words(mut s: &str, win: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut first = true;
    s = s.trim_start();
    while !s.is_empty() {
        let (word, tail) = split_word(s, win);
        if !first {
            out.push(' ');
        }
        first = false;
        out.push_str(&dequote(word, win));
        s = tail.trim_start();
    }
    out
}

fn is_option(word: &str, win: bool) -> bool {
    let w = dequote(word, win);
    w.starts_with('-')
        || (win && w.starts_with('/') && w.len() > 1 && !w[1..].contains(['/', '\\']))
}

enum EnvSplit {
    Next,
    Inline(String),
}

fn env_split_option(word: &str, win: bool) -> Option<EnvSplit> {
    let w = dequote(word, win);
    if w == "-S" || w == "--split-string" {
        return Some(EnvSplit::Next);
    }
    if let Some(rest) = w.strip_prefix("--split-string=") {
        return Some(EnvSplit::Inline(rest.to_owned()));
    }
    let flags = w.strip_prefix('-')?;
    if flags.starts_with('-') {
        return None;
    }
    let (before, after) = flags.split_once('S')?;
    if !before.bytes().all(|b| matches!(b, b'i' | b'0' | b'v')) {
        return None;
    }
    if after.is_empty() {
        Some(EnvSplit::Next)
    } else {
        Some(EnvSplit::Inline(after.to_owned()))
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
fn split(
    s: &str,
    quoted: bool,
    win: bool,
    mut f: impl FnMut(&str) -> ControlFlow<()>,
) -> ControlFlow<()> {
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
                '\\' if !win => {
                    esc = true;
                    false
                }
                '`' if win => {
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
                '\\' if quoted && !win => {
                    esc = true;
                    false
                }
                '`' | '^' if quoted && win => {
                    esc = true;
                    false
                }
                '\'' | '"' if quoted => {
                    quote = Some(c);
                    false
                }
                '&' => !(matches!(was, '>' | '<') || it.peek().is_some_and(|&(_, n)| n == '>')),
                ';' | '|' | '\n' | '\r' | '(' | ')' | '`' => true,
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
fn dequote(word: &str, win: bool) -> String {
    let mut out = String::with_capacity(word.len());
    let mut quote = None;
    let mut it = word.chars();
    while let Some(c) = it.next() {
        match (c, quote) {
            ('`', None | Some('"')) if win => out.extend(it.next()),
            ('^', None) if win => out.extend(it.next()),
            ('\\', _) if win => out.push(c),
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
fn name_of(word: &str, win: bool) -> Cow<'_, str> {
    if win {
        let plain = |c: char| {
            !(c.is_ascii_uppercase() || matches!(c, '/' | '\\' | '\'' | '"' | '`' | '^' | '.'))
        };
        if word.chars().all(plain) {
            return Cow::Borrowed(word);
        }
        let mut name = dequote(word, true).to_ascii_lowercase();
        if let Some(i) = name.rfind(['/', '\\']) {
            name.drain(..=i);
        }
        if let Some(ext) = EXTS.iter().find(|e| name.ends_with(**e)) {
            name.truncate(name.len() - ext.len());
        }
        return Cow::Owned(name);
    }
    let fold = cfg!(target_os = "macos") && word.contains(|c: char| c.is_ascii_uppercase());
    if !fold && !word.contains(['/', '\'', '"', '\\']) {
        return Cow::Borrowed(word);
    }
    let mut name = dequote(word, false);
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
fn split_word(s: &str, win: bool) -> (&str, &str) {
    let mut quote = None;
    let mut escaped = false;
    for (i, c) in s.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match (c, quote) {
            ('\\', None | Some('"')) if !win => escaped = true,
            ('`', None | Some('"')) if win => escaped = true,
            ('^', None) if win => escaped = true,
            ('\'' | '"', None) => quote = Some(c),
            (_, Some(q)) if c == q => quote = None,
            (_, None) if c.is_whitespace() => return s.split_at(i),
            _ => {}
        }
    }
    (s, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pushes(cmd: &str, win: bool) -> bool {
        let test = |s: &str| {
            s.trim_start()
                .starts_with("git push")
                .then_some(Action::Deny)
        };
        strictest(cmd, win, test, None) == Some(Action::Deny)
    }

    #[test]
    fn powershell_and_cmd_separators_split_a_line() {
        for cmd in [
            "echo hi; git push",
            "echo hi && git push",
            "echo hi || git push",
            "dir | git push",
            "dir & git push",
            "echo hi\r\ngit push",
            "echo hi\ngit push",
        ] {
            assert!(pushes(cmd, true), "{cmd}");
        }
        assert!(!pushes("git status", true));
    }

    #[test]
    fn windows_names_fold_case_directories_and_extensions() {
        for cmd in [
            "GIT.EXE push",
            "git.cmd push",
            r#"& "C:\Program Files\Git\bin\git.exe" push"#,
            r"C:\Git\git.exe push",
            "C:/Git/git push",
            "g^it push",
            "g`it push",
        ] {
            assert!(pushes(cmd, true), "{cmd}");
        }
    }

    #[test]
    fn a_shell_string_is_scanned_as_a_command() {
        for cmd in [
            r#"pwsh -NoProfile -Command "git push""#,
            r#"powershell -c 'echo hi; git push'"#,
            r#"cmd /c "echo hi && git push""#,
            r"cmd /c git push",
            r#"Invoke-Expression "git push""#,
        ] {
            assert!(pushes(cmd, true), "{cmd}");
        }
    }

    #[test]
    fn a_backslash_does_not_escape_a_quote_on_windows() {
        assert!(pushes(r#"dir "C:\x\" & git push"#, true));
        assert!(pushes(r"cd C:\x\ && git push", true));
    }

    #[test]
    fn carriage_return_splits_commands() {
        assert!(pushes("echo hi\rgit push", false));
        assert!(pushes("echo hi\rgit push", true));
    }

    #[test]
    fn quoted_arguments_and_env_split_string_are_scanned() {
        for cmd in [
            "git 'push'",
            "git \"push\" origin",
            r"git p\ush",
            "/usr/bin/git 'push'",
            "'git' \"push\"",
            "sudo -u root git 'push'",
            "env -S 'git push'",
            "env -S 'FOO=1 git push'",
            "env -S \"sh -c 'git push'\"",
            "env --split-string 'git push'",
            "env --split-string='FOO=1 git push'",
            "env -iS 'git push'",
            "env -S'git push'",
            "env -S FOO='1 git push'",
        ] {
            assert!(pushes(cmd, false), "{cmd}");
        }
        assert!(pushes("git p^ush", true));
        assert!(pushes("git p`ush", true));
        assert!(pushes(r#"GIT.EXE "push""#, true));
        assert!(!pushes("env -S 'echo hi'", false));
        assert!(!pushes("env -i echo -S 'git push'", false));
    }

    #[test]
    fn many_wrapper_options_do_not_bypass_scan() {
        for cmd in [
            "bash -e -u -x -v -f -h -m -B -c 'git push'",
            "bash -o a -o b -o c -o d -o e -o f -o g -o h -o i -c 'git push'",
            "sudo -E -H -n -P -S -i -k -K -v git push",
            "sudo -u a -u b -u c -u d -u e -u f -u g -u h -u i git push",
            "env -u A -u B -u C -u D -u E -u F -u G -u H -u I git push",
            "env -i -u A -u B -u C -u D -u E -u F -u G -u H -S 'git push'",
        ] {
            assert!(pushes(cmd, false), "{cmd}");
        }
        assert!(pushes(
            r#"cmd /d /q /s /a /u /v:on /e:on /f:on /c "git push""#,
            true
        ));
        let many_opts = format!("sudo {}git push", "-E ".repeat(70));
        let guard_hit = strictest(
            &many_opts,
            false,
            |s| s.starts_with("git push").then_some(Action::Deny),
            Some(Action::Deny),
        );
        assert_eq!(guard_hit, Some(Action::Deny));
        let harmless = "timeout 5 echo 1 2 3 4 5 6 7 8 9 10";
        let harmless_hit = strictest(
            harmless,
            false,
            |s| s.starts_with("git push").then_some(Action::Deny),
            Some(Action::Deny),
        );
        assert_eq!(harmless_hit, None);
    }
}
