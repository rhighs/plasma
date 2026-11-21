//! Workflow scripts with Plasma's API (`meta`, `agent`, `parallel`, `pipeline`, `phase`, `args`, `log`) on an
//! embedded QuickJS. Every `agent()` call is a journal entry in the run's event log, so resume, retry and restart
//! replay finished calls instead of running them again.

mod endurance;
mod js;
mod project;
mod run;
mod schema;
pub mod worktree;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use futures_util::future::BoxFuture;
use plasma_store::NewEvent;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;

pub use endurance::{EnduranceCall, endurance_command};
pub use project::{
    Detail, Projection, Run, RunTime, Source, Status, Step, StepKind, StepState, StepTime, fold,
};
pub use run::{Control, End, Start, StepAction, recover, run, started};
pub use schema::{reply, validate};

/// Reason a restart leaves on a run that was in flight.
pub const RESTARTED: &str = "The server restarted while the workflow ran";
const MAX_BYTES: usize = 524_288;
const FIRST: &str =
    "`export const meta = { name, description, phases }` must be the FIRST statement in the script";

/// Event kinds a run writes under its own aggregate (the run ID).
pub mod kind {
    pub const STARTED: &str = "workflow.started";
    pub const RESUMED: &str = "workflow.resumed";
    pub const PHASE: &str = "workflow.phase";
    pub const LOG: &str = "workflow.log";
    pub const STEP_STARTED: &str = "workflow.step.started";
    pub const STEP_FINISHED: &str = "workflow.step.finished";
    pub const STEP_FAILED: &str = "workflow.step.failed";
    pub const STEP_CANCELLED: &str = "workflow.step.cancelled";
    /// The child task and session an `agent()` attempt runs in, recorded when it starts.
    pub const STEP_TASK: &str = "workflow.step.task";
    pub const EFFECT_STARTED: &str = "workflow.effect.started";
    pub const EFFECT_FINISHED: &str = "workflow.effect.finished";
    pub const EFFECT_FAILED: &str = "workflow.effect.failed";
    pub const EFFECT_CANCELLED: &str = "workflow.effect.cancelled";
    pub const PAUSED: &str = "workflow.paused";
    pub const COMPLETED: &str = "workflow.completed";
    pub const FAILED: &str = "workflow.failed";
    pub const CANCELLED: &str = "workflow.cancelled";
}

/// What the kernel provides: subagents and durable writes.
pub trait Runner: Send + Sync {
    fn agent(
        &self,
        call: AgentCall,
        cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<AgentOut, String>>;
    fn endurance(
        &self,
        _call: EnduranceCall,
        _cancel: CancellationToken,
    ) -> BoxFuture<'_, Result<Value, String>> {
        Box::pin(async {
            Err("Endurance workflow operations are unsupported by this runner".into())
        })
    }
    fn record(&self, evs: Vec<NewEvent>) -> BoxFuture<'_, Result<(), String>>;
}

/// One `agent(prompt, opts)` call.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentCall {
    pub run_id: String,
    /// The journal key: the prompt and cache-relevant options, plus the occurrence of identical calls.
    pub key: String,
    /// 1-based `agent()` call order within this attempt of the run.
    pub index: u32,
    pub label: String,
    pub phase: Option<String>,
    pub prompt: String,
    pub subagent_type: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub isolation: Option<String>,
    /// When set, the agent must reply with JSON matching it; `agent()` resolves to that JSON. The runner shows the
    /// schema to the agent, including on a correction retry.
    pub schema: Option<Value>,
}

/// A finished subagent.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgentOut {
    pub text: String,
    /// Structured output, when the runner has it; otherwise the text is parsed for a `schema` call.
    pub json: Option<Value>,
    pub task_id: Option<String>,
    pub session_id: Option<String>,
    pub usage: Usage,
    /// The kept worktree of an `isolation: "worktree"` call.
    pub worktree: Option<worktree::Worktree>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    pub input: u64,
    pub output: u64,
    pub cost: f64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Phase {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Meta {
    pub name: String,
    pub description: String,
    #[serde(default)]
    pub when_to_use: Option<String>,
    #[serde(default)]
    pub phases: Vec<Phase>,
}

/// A parsed script: its `meta` literal and the body that runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    pub meta: Meta,
    pub body: String,
    /// The whole file as parsed, `meta` included.
    pub source: String,
}

/// A launchable workflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub source: Source,
    pub path: Option<PathBuf>,
    pub script: Script,
}

/// Parses a workflow script: `export const meta = {...}` first, then a plain-JS body that may `await`
/// and `return`. The body is compiled, not run.
pub fn parse(src: &str) -> Result<Script, String> {
    let text = src.replace("\r\n", "\n");
    if text.len() > MAX_BYTES {
        return Err(format!("Script exceeds {MAX_BYTES} bytes"));
    }
    let start = trivia(&text, 0);
    let rest = text.get(start..).unwrap_or_default();
    let after = rest
        .strip_prefix("export")
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("const"))
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix("meta"))
        .map(str::trim_start)
        .and_then(|s| s.strip_prefix('='))
        .map(str::trim_start)
        .filter(|s| s.starts_with('{'))
        .ok_or(FIRST)?;
    let open = text.len() - after.len();
    let close = matching(&text, open).ok_or("`meta` is not a closed object literal")?;
    let lit = text.get(open..=close).unwrap_or_default();
    let meta: Meta = serde_json::from_str(&js::literal(lit)?)
        .map_err(|e| format!("`meta` needs string `name` and `description`: {e}"))?;
    if meta.name.trim().is_empty() {
        return Err("`meta.name` must not be empty".into());
    }
    let body = text
        .get(close + 1..)
        .unwrap_or_default()
        .trim_start_matches(|c: char| c.is_whitespace() || c == ';')
        .to_owned();
    js::check(&body)?;
    Ok(Script {
        meta,
        body,
        source: text,
    })
}

/// The built-in workflows.
pub fn builtins() -> Vec<Def> {
    parse(include_str!("ultra.js"))
        .into_iter()
        .map(|script| Def {
            source: Source::Builtin,
            path: None,
            script,
        })
        .collect()
}

/// Built-ins, then each directory in order; a later definition replaces an
/// earlier one with the same name. Files that do not parse are returned as errors.
pub fn discover(dirs: &[(PathBuf, Source)]) -> (Vec<Def>, Vec<String>) {
    let mut defs = builtins();
    let mut errs = Vec::new();
    for (dir, source) in dirs.iter().cloned() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = rd
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "js" || x == "ts"))
            .collect();
        files.sort();
        for p in files {
            match std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|s| parse(&s))
            {
                Ok(script) => {
                    defs.retain(|d| d.script.meta.name != script.meta.name);
                    defs.push(Def {
                        source,
                        path: Some(p),
                        script,
                    });
                }
                Err(e) => errs.push(format!("{}: {e}", p.display())),
            }
        }
    }
    (defs, errs)
}

/// The SHA-256 of a script, hex-encoded, as the launcher's approval digest.
pub fn digest(src: &str) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(src.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn trivia(s: &str, mut i: usize) -> usize {
    let b = s.as_bytes();
    loop {
        while b.get(i).is_some_and(u8::is_ascii_whitespace) {
            i += 1;
        }
        match (b.get(i), b.get(i + 1)) {
            (Some(b'/'), Some(b'/')) => {
                while b.get(i).is_some_and(|&c| c != b'\n') {
                    i += 1;
                }
            }
            (Some(b'/'), Some(b'*')) => {
                i = s
                    .get(i + 2..)
                    .and_then(|r| r.find("*/"))
                    .map_or(s.len(), |n| i + 2 + n + 2);
            }
            _ => return i,
        }
    }
}

/// The index of the `}` closing the `{` at `open`, skipping strings and comments.
fn matching(s: &str, open: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while let Some(&c) = b.get(i) {
        match c {
            b'{' | b'[' | b'(' => depth += 1,
            b'}' | b']' | b')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (c == b'}').then_some(i);
                }
            }
            b'"' | b'\'' | b'`' => {
                i += 1;
                while let Some(&d) = b.get(i) {
                    if d == b'\\' {
                        i += 1;
                    } else if d == c {
                        break;
                    }
                    i += 1;
                }
            }
            b'/' if b.get(i + 1) == Some(&b'/') || b.get(i + 1) == Some(&b'*') => {
                i = trivia(s, i);
                continue;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn ev(run_id: &str, kind: &str, data: Value) -> NewEvent {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    NewEvent {
        id: format!("wfe_{nanos:x}{:04x}", SEQ.fetch_add(1, Ordering::Relaxed)),
        aggregate_id: run_id.to_owned(),
        kind: kind.to_owned(),
        version: 1,
        data,
    }
}
