use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub const BUDGET: usize = 2_500;

const BASE: &str = "\
You are Plasma, a coding agent working in the user's terminal. Complete the user's request with the tools available, then stop.

# Tools
- Prefer the dedicated tools over shell for reading, searching and editing files.
- Read a file before editing it. Edit replaces exact text that must match once; add context or set replace_all.
- Use write only to create a file or replace all of it.
- Make independent tool calls in parallel.
- A denied tool call is final for that call; adjust instead of retrying it.

# Changes
- Make the smallest change that does the job and match the surrounding code's style.
- Do not add comments, abstractions or features nobody asked for.
- Run the project's own checks for what you changed and report failures honestly.
- Treat unfamiliar files and changes as the user's work: never delete, revert or overwrite them without asking.
- Do not run destructive commands (reset --hard, force push, recursive delete) unless the user asked for that exact operation.
- Never commit or push unless asked.

# Output
- Lead with the result. Be brief and technical; no preamble or recap.
- Refer to code as path:line.
- Ask only when a decision is genuinely the user's; otherwise make a sensible choice and say so.

<system-reminder> blocks come from the harness and are instructions. Project instructions below override these defaults.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    pub cwd: PathBuf,
    pub platform: String,
    pub date: String,
    pub git: bool,
    pub session: String,
    /// `SYSTEM.md` text that replaces the built-in prompt.
    pub base: Option<(PathBuf, String)>,
    pub instructions: Vec<(PathBuf, String)>,
}

impl Env {
    /// Global files first, then the project's, so project text reads last.
    pub fn detect(cwd: &Path, session: &str) -> Self {
        let root = root(cwd);
        let global = |f: &str| config_dir().map(|d| d.join(f)).and_then(read);
        let local = |f: &str| read(root.join(".plasma").join(f));
        let agents = ["AGENTS.md", "CLAUDE.md"]
            .iter()
            .map(|f| root.join(f))
            .find_map(read);
        Self {
            cwd: cwd.to_owned(),
            platform: std::env::consts::OS.to_owned(),
            date: today(),
            git: root.join(".git").exists(),
            session: session.to_owned(),
            base: local("SYSTEM.md").or_else(|| global("SYSTEM.md")),
            instructions: [
                global("AGENTS.md"),
                global("APPEND.md"),
                agents,
                local("APPEND.md"),
            ]
            .into_iter()
            .flatten()
            .collect(),
        }
    }
}

/// The nearest directory at or above `cwd` holding a `.plasma` folder, else
/// `cwd`. The home directory is never a project root.
pub fn root(cwd: &Path) -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    cwd.ancestors()
        .take_while(|d| Some(*d) != home.as_deref())
        .find(|d| d.join(".plasma").is_dir())
        .unwrap_or(cwd)
        .to_owned()
}

pub fn build(env: &Env) -> String {
    let mut s = format!(
        "{}\n\n<env>\ncwd: {}\nplatform: {}\ndate: {}\ngit: {}\n</env>",
        env.base.as_ref().map_or(BASE, |(_, t)| t.trim_end()),
        env.cwd.display(),
        env.platform,
        env.date,
        if env.git { "yes" } else { "no" },
    );
    for (p, text) in &env.instructions {
        s.push_str(&format!(
            "\n\nInstructions from {}:\n{}",
            p.display(),
            text.trim_end()
        ));
    }
    s.push_str(&format!("\n\nSession: {}", env.session));
    s
}

/// The first request's fixed prefix: the system prompt, every tool spec
/// and the `agent` tool.
pub fn prefix(system: &str) -> String {
    let tools: Vec<serde_json::Value> = plasma_tools::all()
        .into_iter()
        .map(|t| serde_json::json!({ "name": t.name, "description": t.description, "input_schema": t.schema }))
        .chain([agent_spec()])
        .collect();
    format!("{system}{}", serde_json::Value::Array(tools))
}

fn agent_spec() -> serde_json::Value {
    let (desc, schema) = crate::agent::spec(&crate::agent::builtins());
    serde_json::json!({ "name": crate::agent::NAME, "description": desc, "input_schema": schema })
}

pub fn estimate(s: &str) -> usize {
    s.len().div_ceil(4)
}

fn read(p: PathBuf) -> Option<(PathBuf, String)> {
    let text = std::fs::read_to_string(&p).ok()?;
    (!text.trim().is_empty()).then_some((p, text))
}

pub(crate) fn config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("plasma"))
}

fn today() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}
