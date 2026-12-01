//! Agent types: built-ins plus markdown files with frontmatter in `.plasma/agents`.
//! Only the operator picks one, by mentioning `@name` in a prompt; the model's
//! `agent` tool runs plain subagents.

use std::path::Path;

use serde_json::{Value, json};

pub const NAME: &str = "agent";

pub(crate) fn slug(name: &str, sid: &str) -> String {
    let mut out = String::new();
    let mut separator = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            if separator && !out.is_empty() {
                out.push('-');
            }
            out.push(ch.to_ascii_lowercase());
            separator = false;
        } else {
            separator = true;
        }
    }
    out.truncate(48);
    if out.is_empty() {
        return sid
            .strip_prefix("ses_")
            .unwrap_or(sid)
            .chars()
            .take(8)
            .collect();
    }
    out.trim_end_matches('-').to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    pub description: String,
    /// Plasma tool names; `None` means every tool.
    pub tools: Option<Vec<String>>,
    /// Tools taken away from `tools`, or from every tool when that is `None`.
    pub deny: Vec<String>,
    /// `<provider>/<model>`; anything else inherits the parent's model.
    pub model: Option<String>,
    pub prompt: String,
}

pub fn builtins() -> Vec<Def> {
    vec![Def {
        name: "harness-optimizer".into(),
        description: "Find wasted tokens in past sessions; propose prompt and harness edits."
            .into(),
        tools: Some(vec![
            "read".into(),
            "glob".into(),
            "grep".into(),
            "shell".into(),
        ]),
        deny: Vec::new(),
        model: None,
        prompt: OPTIMIZER.into(),
    }]
}

impl Def {
    /// Whether the agent may use `tool`.
    pub fn allows(&self, tool: &str) -> bool {
        self.tools
            .as_ref()
            .is_none_or(|t| t.iter().any(|n| n.eq_ignore_ascii_case(tool)))
            && !self.denies(tool)
    }

    /// Whether `tool` is taken away: named in `deny`, or an MCP tool of a
    /// server that `mcp__<server>` in `deny` names.
    pub fn denies(&self, tool: &str) -> bool {
        self.deny.iter().any(|d| {
            d.eq_ignore_ascii_case(tool)
                || (d == plasma_mcp::PREFIX
                    && tool
                        .get(..d.len())
                        .is_some_and(|h| h.eq_ignore_ascii_case(d)))
                || (d.starts_with(plasma_mcp::PREFIX)
                    && tool
                        .get(..d.len())
                        .is_some_and(|h| h.eq_ignore_ascii_case(d))
                    && tool[d.len()..].starts_with("__"))
        })
    }
}

const OPTIMIZER: &str = "You cut the tokens Plasma wastes, using its own session history.
1. Inspect recent session logs under `~/.local/share/plasma/store/sessions/*.jsonl` (or `$XDG_DATA_HOME/plasma/store/sessions/`) and pick ones with high step counts, cost or failures.
2. Read the JSONL events of two or three high-cost sessions and find the cause: the instruction, tool description, output size or missing guidance that made the model spend the tokens.
3. Read the prompt in effect: `plasma config` lists the .plasma layers and `plasma config --prompt` prints the system prompt; read the SYSTEM.md and APPEND.md files it names. When the working directory is the plasma repository, also read crates/plasma-kernel/src/prompt.rs and the tool descriptions in crates/plasma-tools/src.
4. Propose concrete edits ranked by estimated tokens saved per session: file, exact text to remove, add or replace, and the session numbers behind the estimate. Never invent numbers. Prefer removing text to adding it: prompt tokens are paid on every step. Harness changes such as output limits or truncation count too.
5. Apply only the edits the user approved. After changing prompt.rs or a tool description, run `cargo test -p plasma-kernel --test prompt`.";

/// Built-ins, then `agents/` in every `.plasma` layer, outermost first;
/// a later definition replaces an earlier one with the same name.
pub fn defs(dir: &Path) -> Vec<Def> {
    let global = crate::prompt::global();
    let mut out = builtins();
    for layer in crate::prompt::layers(dir) {
        let is_global = global.as_deref() == Some(layer.as_path());
        let d = layer.join("agents");
        if !is_global
            && (std::fs::symlink_metadata(&layer).is_ok_and(|m| m.is_symlink())
                || std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_symlink()))
        {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut files: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        for def in files.iter().filter_map(|p| {
            let rel = Path::new("agents").join(p.file_name()?);
            let text = crate::prompt::read_layer_file(&layer, &rel, is_global)?;
            parse(&text)
        }) {
            out.retain(|x| x.name != def.name);
            out.push(def);
        }
    }
    out
}

/// Frontmatter keys are `name`, `description`, `tools` and `disallowedTools`
/// (comma list or YAML list) and `model`; the body is the agent's prompt.
pub fn parse(src: &str) -> Option<Def> {
    let rest = src.strip_prefix("---")?;
    let (head, body) = rest.split_once("\n---")?;
    let mut name = None;
    let mut description = String::new();
    let mut tools: Option<Vec<String>> = None;
    let mut deny: Vec<String> = Vec::new();
    let mut model = None;
    let mut list = "";
    for line in head.lines() {
        if let Some(item) = line.trim().strip_prefix("- ")
            && !list.is_empty()
        {
            match list {
                "tools" => tools.get_or_insert_with(Vec::new).extend(tool(item)),
                _ => deny.extend(denied(item)),
            }
            continue;
        }
        list = "";
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim().trim_matches('"').trim_matches('\'');
        match k.trim() {
            "name" => name = Some(v.to_owned()),
            "description" => v.clone_into(&mut description),
            "model" => model = v.contains('/').then(|| v.to_owned()),
            "tools" if v.is_empty() => list = "tools",
            "tools" => {
                tools = Some(
                    v.trim_matches(['[', ']'])
                        .split(',')
                        .filter_map(tool)
                        .collect(),
                );
            }
            "disallowedTools" | "disallowed-tools" if v.is_empty() => list = "deny",
            "disallowedTools" | "disallowed-tools" => {
                deny = items(v).iter().filter_map(|i| denied(i)).collect();
            }
            _ => {}
        }
    }
    Some(Def {
        name: name.filter(|n| !n.is_empty())?,
        description,
        tools,
        deny,
        model,
        prompt: body.trim_start_matches(|c| c != '\n').trim().to_owned(),
    })
}

/// The plasma tool a Claude Code tool name stands for.
pub(crate) fn claude_tool(name: &str) -> String {
    match name {
        "bash" => "shell",
        "webfetch" => "web_fetch",
        "websearch" => "web_search",
        "task" => NAME,
        other => other,
    }
    .to_owned()
}

/// The entries of a comma list; a comma inside parentheses stays in its entry.
fn items(v: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut depth = 0u32;
    for c in v.trim().trim_matches(['[', ']']).chars() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                out.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(last) = out.last_mut() {
            last.push(c);
        }
    }
    out
}

/// A `disallowedTools` entry takes a whole tool away: a scoped one such as
/// `Bash(rm *)` names the tool, and `mcp__srv`, `mcp__srv__*`, or `mcp__*` an MCP server or all MCP tools.
fn denied(item: &str) -> Option<String> {
    let name = tool(item.split('(').next().unwrap_or(item))?;
    if !name.starts_with(plasma_mcp::PREFIX) {
        return Some(name);
    }
    if name == "mcp__*" || name == plasma_mcp::PREFIX {
        return Some(plasma_mcp::PREFIX.to_owned());
    }
    if let Some(prefix) = name.strip_suffix("__*") {
        return Some(prefix.to_owned());
    }
    Some(name.strip_suffix('*').unwrap_or(&name).to_owned())
}

fn tool(s: &str) -> Option<String> {
    let s = s.trim().trim_matches('"').trim_matches('\'').to_lowercase();
    (!s.is_empty()).then(|| claude_tool(&s))
}

pub fn find<'a>(defs: &'a [Def], name: &str) -> Option<&'a Def> {
    defs.iter().find(|d| d.name == name)
}

/// The first agent type `text` mentions as `@name`.
pub fn mentioned<'a>(defs: &'a [Def], text: &str) -> Option<&'a Def> {
    text.split_whitespace()
        .filter_map(|w| w.strip_prefix('@'))
        .find_map(|n| find(defs, n.trim_end_matches([',', '.', ':', ';', '!', '?'])))
}

/// The model-visible `agent` tool.
pub fn spec() -> (String, Value) {
    let desc =
        "Spawn a subagent (default), list models, switch self/subagent model, or compact context.";
    let s = json!({ "type": "string" });
    let schema = json!({
        "type": "object",
        "properties": {
            "action": { "enum": ["spawn", "models", "set_model", "compact"] },
            "description": { "type": "string", "description": "3-5 words" },
            "prompt": s,
            "run_in_background": { "type": "boolean" },
            "model": { "type": "string", "description": "fast, strong, inherit, <provider>/<model>[#<effort>] or <model>" },
            "target": { "type": "string", "description": "self or subagent name/id" },
            "name": { "type": "string" },
            "agent": s,
            "workspace": { "enum": ["inherit", "worktree"] },
        },
    });
    (desc.to_owned(), schema)
}
