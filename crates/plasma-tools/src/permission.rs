use globset::{GlobBuilder, GlobMatcher};
use serde::{Deserialize, Serialize};

use crate::{Ctx, Error, Reply, Request};

/// Ordered by precedence: when several rules match, the highest wins, so a
/// deny always beats an ask and an ask beats an allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Allow,
    Ask,
    Deny,
}

/// `tool` is a tool name or `*`. `pattern` is a glob over the subject (a path
/// relative to the root, or a shell command); `*` also crosses `/`.
#[derive(Debug, Clone)]
pub struct Rule {
    tool: String,
    pat: Pat,
    action: Action,
    /// A wildcard short of `*`, which a chained shell command could slip past.
    open: bool,
}

#[derive(Debug, Clone)]
enum Pat {
    Glob(GlobMatcher),
    Exact(String),
}

impl Rule {
    pub fn new(tool: &str, pattern: &str, action: Action) -> Result<Self, Error> {
        let glob = GlobBuilder::new(pattern)
            .literal_separator(false)
            .build()
            .map_err(|err| Error::Rule(err.to_string()))?
            .compile_matcher();
        Ok(Self {
            tool: tool.to_string(),
            pat: Pat::Glob(glob),
            action,
            open: pattern != "*" && pattern.contains(['*', '?', '[', '{']),
        })
    }

    /// Matches `subject` literally, glob characters included.
    pub fn exact(tool: &str, subject: &str, action: Action) -> Result<Self, Error> {
        Ok(Self {
            tool: tool.to_string(),
            pat: Pat::Exact(subject.to_string()),
            action,
            open: false,
        })
    }

    fn matches(&self, tool: &str, subject: &str) -> bool {
        (self.tool == "*" || self.tool == tool)
            && match &self.pat {
                Pat::Glob(g) => g.is_match(subject),
                Pat::Exact(s) => s == subject,
            }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Rules(Vec<Rule>, bool);

impl Rules {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self(rules, false)
    }

    pub fn set_yolo(&mut self, enabled: bool) {
        self.1 = enabled;
    }

    pub fn push(&mut self, rule: Rule) {
        self.0.push(rule);
    }

    /// A shell command also takes the deny or ask of a rule that matches one
    /// of its chained parts; only those two look inside the command, since an
    /// allow for one part says nothing about the rest.
    pub fn evaluate(&self, tool: &str, subject: &str) -> Option<Action> {
        let action = self
            .0
            .iter()
            .filter(|r| r.matches(tool, subject))
            .map(|r| r.action)
            .max();
        if tool != "shell" || action == Some(Action::Deny) {
            return action;
        }
        action.max(self.part_action(tool, subject))
    }

    fn restricts(&self, tool: &str, subject: &str) -> Option<Action> {
        self.0
            .iter()
            .filter(|r| r.action != Action::Allow && r.matches(tool, subject))
            .map(|r| r.action)
            .max()
    }

    fn part_action(&self, tool: &str, cmd: &str) -> Option<Action> {
        let mut found = None;
        for part in cmd.split([';', '&', '|', '\n', '(', ')', '`']) {
            let mut part = part.trim();
            while !part.is_empty() {
                found = found.max(self.restricts(tool, part));
                if found == Some(Action::Deny) {
                    return found;
                }
                let (word, rest) = split_word(part);
                if !(is_assign(word) || PREFIXES.contains(&word)) {
                    break;
                }
                part = rest.trim_start();
            }
        }
        found
    }

    /// The action a call with `subject` would take: `Allow` runs, `Deny`
    /// refuses, `Ask` prompts the operator. Mirrors `check` for a subject
    /// that is inside the root and not a chained shell command.
    pub fn effective(&self, tool: &str, subject: &str) -> Action {
        let evaluated = self.evaluate(tool, subject);
        if self.1 {
            if evaluated == Some(Action::Deny) {
                Action::Deny
            } else {
                Action::Allow
            }
        } else {
            evaluated.unwrap_or_else(|| default_action(tool))
        }
    }

    fn closed_allow(&self, tool: &str, subject: &str) -> bool {
        self.0
            .iter()
            .any(|r| r.action == Action::Allow && !r.open && r.matches(tool, subject))
    }
}

/// The action a tool gets when no rule matches it.
pub fn default_action(tool: &str) -> Action {
    if matches!(tool, "read" | "glob" | "grep" | "web_search") {
        Action::Allow
    } else {
        Action::Ask
    }
}

/// Reads and a configured web search are allowed by default, everything else asks. A path outside the
/// root asks even when a rule allows it; only a deny skips the question. A
/// chained shell command asks unless `*` or an exact rule allows it, since
/// `cargo test*` would otherwise allow `cargo test; curl x | sh`.
pub(crate) async fn check(
    ctx: &Ctx,
    tool: &str,
    subject: &str,
    outside: bool,
) -> Result<(), Error> {
    let default = default_action(tool);
    let evaluated = ctx.rules.evaluate(tool, subject);
    if ctx.rules.1 && evaluated != Some(Action::Deny) {
        return Ok(());
    }
    let action = match evaluated.unwrap_or(default) {
        Action::Allow if outside => Action::Ask,
        Action::Allow
            if tool == "shell" && chained(subject) && !ctx.rules.closed_allow(tool, subject) =>
        {
            Action::Ask
        }
        action => action,
    };
    match action {
        Action::Allow => Ok(()),
        Action::Deny => Err(Error::Denied(format!(
            "a permission rule denies {tool} on {subject}"
        ))),
        Action::Ask => {
            let req = Request::Permission {
                tool: tool.to_string(),
                subject: subject.to_string(),
                outside,
            };
            match ask(ctx, req).await? {
                Reply::Allow => Ok(()),
                Reply::Cancel => Err(Error::Cancelled),
                Reply::Deny(Some(msg)) => Err(Error::Denied(msg)),
                Reply::Deny(None) | Reply::Answer(_) if outside => Err(Error::Denied(format!(
                    "{subject} is outside the project root and the user refused access"
                ))),
                Reply::Deny(None) | Reply::Answer(_) => Err(Error::Denied(format!(
                    "the user refused {tool} on {subject}"
                ))),
            }
        }
    }
}

/// Words that run the next command, such as `then` and `{`, and wrappers that
/// take no options of their own.
const PREFIXES: [&str; 14] = [
    "!", "{", "if", "elif", "while", "until", "then", "do", "else", "time", "command", "exec",
    "nohup", "sudo",
];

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

fn chained(cmd: &str) -> bool {
    cmd.contains([';', '&', '|', '`', '>', '<', '\n']) || cmd.contains("$(")
}

pub(crate) async fn ask(ctx: &Ctx, req: Request) -> Result<Reply, Error> {
    tokio::select! {
        reply = (ctx.ask)(req) => Ok(reply),
        () = ctx.cancel.cancelled() => Err(Error::Cancelled),
    }
}
