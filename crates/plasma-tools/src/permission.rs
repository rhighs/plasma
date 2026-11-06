use globset::{GlobBuilder, GlobMatcher};
use serde::Deserialize;

use crate::{Ctx, Error, Reply, Request};

/// Ordered by precedence: when several rules match, the highest wins, so a
/// deny always beats an ask and an ask beats an allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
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
    glob: GlobMatcher,
    action: Action,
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
            glob,
            action,
        })
    }

    /// Matches `subject` literally, glob characters included.
    pub fn exact(tool: &str, subject: &str, action: Action) -> Result<Self, Error> {
        Self::new(tool, &globset::escape(subject), action)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Rules(Vec<Rule>);

impl Rules {
    pub fn new(rules: Vec<Rule>) -> Self {
        Self(rules)
    }

    pub fn push(&mut self, rule: Rule) {
        self.0.push(rule);
    }

    pub fn evaluate(&self, tool: &str, subject: &str) -> Option<Action> {
        self.0
            .iter()
            .filter(|r| (r.tool == "*" || r.tool == tool) && r.glob.is_match(subject))
            .map(|r| r.action)
            .max()
    }
}

/// Reads are allowed by default, everything else asks. A path outside the
/// root asks even when a rule allows it; only a deny skips the question.
pub(crate) async fn check(
    ctx: &Ctx,
    tool: &str,
    subject: &str,
    outside: bool,
) -> Result<(), Error> {
    let default = if matches!(tool, "read" | "glob" | "grep") {
        Action::Allow
    } else {
        Action::Ask
    };
    let action = match ctx.rules.evaluate(tool, subject).unwrap_or(default) {
        Action::Allow if outside => Action::Ask,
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

pub(crate) async fn ask(ctx: &Ctx, req: Request) -> Result<Reply, Error> {
    tokio::select! {
        reply = (ctx.ask)(req) => Ok(reply),
        () = ctx.cancel.cancelled() => Err(Error::Cancelled),
    }
}
