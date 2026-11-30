use globset::{GlobBuilder, GlobMatcher};
use serde::{Deserialize, Serialize};

use crate::{Ctx, Error, Reply, Request, chain};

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

    pub fn yolo(&self) -> bool {
        self.1
    }

    pub fn set_yolo(&mut self, enabled: bool) {
        self.1 = enabled;
    }

    pub fn push(&mut self, rule: Rule) {
        self.0.push(rule);
    }

    /// A shell command also takes the deny or ask of a rule that matches one
    /// of the commands it may run (see `chain::strictest`); only those two
    /// look inside the command, since an allow for one part says nothing about
    /// the rest.
    pub fn evaluate(&self, tool: &str, subject: &str) -> Option<Action> {
        if tool == "shell"
            && subject.len() > chain::MAX_LEN
            && let Some(action) = self.guard(tool)
        {
            return Some(action);
        }
        let action = self
            .0
            .iter()
            .filter(|r| r.matches(tool, subject))
            .map(|r| r.action)
            .max();
        if tool != "shell" || action == Some(Action::Deny) {
            return action;
        }
        action.max(chain::strictest(
            subject,
            crate::flavor::get().windows(),
            |s| self.restricts(tool, s),
            self.guard(tool),
        ))
    }

    fn restricts(&self, tool: &str, subject: &str) -> Option<Action> {
        self.0
            .iter()
            .filter(|r| r.action != Action::Allow && r.matches(tool, subject))
            .map(|r| r.action)
            .max()
    }

    /// The strictest deny or ask any rule for `tool` holds.
    fn guard(&self, tool: &str) -> Option<Action> {
        self.0
            .iter()
            .filter(|r| r.action != Action::Allow && (r.tool == "*" || r.tool == tool))
            .map(|r| r.action)
            .max()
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
                Reply::Deny(None) | Reply::Answer(_) | Reply::Posted(_) if outside => {
                    Err(Error::Denied(format!(
                        "{subject} is outside the project root and the user refused access"
                    )))
                }
                Reply::Deny(None) | Reply::Answer(_) | Reply::Posted(_) => Err(Error::Denied(
                    format!("the user refused {tool} on {subject}"),
                )),
            }
        }
    }
}

fn chained(cmd: &str) -> bool {
    cmd.contains([';', '&', '|', '`', '>', '<', '\n', '\r'])
        || cmd.contains("$(")
        || cmd.contains("@(")
}

pub(crate) async fn ask(ctx: &Ctx, req: Request) -> Result<Reply, Error> {
    tokio::select! {
        reply = (ctx.ask)(req) => Ok(reply),
        () = ctx.cancel.cancelled() => Err(Error::Cancelled),
    }
}
