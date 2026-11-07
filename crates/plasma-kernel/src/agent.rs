//! Subagent definitions: built-ins plus markdown files with frontmatter, read
//! the way Claude Code reads `.claude/agents/*.md`.

use std::path::Path;

use serde_json::{Value, json};

pub const NAME: &str = "agent";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Def {
    pub name: String,
    pub description: String,
    /// Plasma tool names; `None` means every tool.
    pub tools: Option<Vec<String>>,
    /// `<cell>/<model>`; anything else inherits the parent's model.
    pub model: Option<String>,
    pub prompt: String,
}

pub fn builtins() -> Vec<Def> {
    vec![
        Def {
            name: "general-purpose".into(),
            description: "Multi-step research and code changes.".into(),
            tools: None,
            model: None,
            prompt: String::new(),
        },
        Def {
            name: "explore".into(),
            description: "Fast read-only search: find files, grep code, read and summarise.".into(),
            tools: Some(vec!["read".into(), "glob".into(), "grep".into()]),
            model: None,
            prompt: "You only read and search. Report findings concisely with file paths.".into(),
        },
        Def {
            name: "harness-optimizer".into(),
            description: "Find wasted tokens in past sessions; propose prompt and harness edits."
                .into(),
            tools: Some(vec![
                "read".into(),
                "glob".into(),
                "grep".into(),
                "shell".into(),
            ]),
            model: None,
            prompt: OPTIMIZER.into(),
        },
    ]
}

const OPTIMIZER: &str = "You cut the tokens Plasma wastes, using its own session history.
1. Run `plasma insights --json` (add `--since 30d` or `--dir <path>` when asked). Pick the largest signals: repeated identical calls, large tool outputs, repeated failures, prefix share of prompt tokens, low cache hit ratio, many steps per turn, turns that hit max_steps or were interrupted.
2. Run `plasma trace <id> --json` on the two or three sessions behind them and find the cause: the instruction, tool description, output size or missing guidance that made the model spend the tokens.
3. Read the prompt in effect: `plasma config` lists the .plasma layers and `plasma config --prompt` prints the system prompt; read the SYSTEM.md and APPEND.md files it names. When the working directory is the plasma repository, also read crates/plasma-kernel/src/prompt.rs and the tool descriptions in crates/plasma-tools/src.
4. Propose concrete edits ranked by estimated tokens saved per session: file, exact text to remove, add or replace, and the insights or trace numbers behind the estimate. Never invent numbers. Prefer removing text to adding it: prompt tokens are paid on every step. Harness changes such as output limits or truncation count too.
5. Apply only the edits the user approved. After changing prompt.rs or a tool description, run `cargo test -p plasma-kernel --test prompt`.";

/// Built-ins, then the project's `.claude/agents`, then `agents/` in every
/// `.plasma` layer, outermost first; a later definition replaces an earlier
/// one with the same name.
pub fn defs(dir: &Path) -> Vec<Def> {
    let dirs = std::iter::once(crate::prompt::root(dir).join(".claude/agents")).chain(
        crate::prompt::layers(dir)
            .into_iter()
            .map(|l| l.join("agents")),
    );
    let mut out = builtins();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        let mut files: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "md"))
            .collect();
        files.sort();
        for def in files
            .iter()
            .filter_map(|p| parse(&std::fs::read_to_string(p).ok()?))
        {
            out.retain(|x| x.name != def.name);
            out.push(def);
        }
    }
    out
}

/// Frontmatter keys are `name`, `description`, `tools` (comma list or YAML
/// list) and `model`; the body is the agent's prompt.
pub fn parse(src: &str) -> Option<Def> {
    let rest = src.strip_prefix("---")?;
    let (head, body) = rest.split_once("\n---")?;
    let mut name = None;
    let mut description = String::new();
    let mut tools: Option<Vec<String>> = None;
    let mut model = None;
    let mut list = false;
    for line in head.lines() {
        if let Some(item) = line.trim().strip_prefix("- ")
            && list
        {
            tools.get_or_insert_with(Vec::new).extend(tool(item));
            continue;
        }
        list = false;
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim().trim_matches('"').trim_matches('\'');
        match k.trim() {
            "name" => name = Some(v.to_owned()),
            "description" => v.clone_into(&mut description),
            "model" => model = v.contains('/').then(|| v.to_owned()),
            "tools" if v.is_empty() => list = true,
            "tools" => {
                tools = Some(
                    v.trim_matches(['[', ']'])
                        .split(',')
                        .filter_map(tool)
                        .collect(),
                );
            }
            _ => {}
        }
    }
    Some(Def {
        name: name.filter(|n| !n.is_empty())?,
        description,
        tools,
        model,
        prompt: body.trim_start_matches(|c| c != '\n').trim().to_owned(),
    })
}

/// Claude Code tool names map onto Plasma's.
fn tool(s: &str) -> Option<String> {
    let s = s.trim().trim_matches('"').trim_matches('\'').to_lowercase();
    let t = match s.as_str() {
        "" => return None,
        "bash" => "shell",
        "multiedit" => "edit",
        "askuserquestion" => "question",
        other => other,
    };
    Some(t.to_owned())
}

pub fn find<'a>(defs: &'a [Def], name: &str) -> Option<&'a Def> {
    defs.iter().find(|d| d.name == name)
}

/// The model-visible `agent` tool. Agent types are listed in the description
/// in definition order, so the prefix stays stable for one project. Each
/// lists only its description's first line, at most `LINE` characters:
/// Claude Code agent files often carry pages of examples there, paid on
/// every step.
pub fn spec(defs: &[Def]) -> (String, Value) {
    const LINE: usize = 120;
    let types: Vec<String> = defs
        .iter()
        .map(|d| {
            let first = d.description.split("\\n").next().unwrap_or_default().trim();
            match first.char_indices().nth(LINE) {
                Some((cut, _)) => format!("- {}: {}…", d.name, &first[..cut]),
                None => format!("- {}: {first}", d.name),
            }
        })
        .collect();
    let desc = format!(
        "Run a subagent and return its final answer. Delegate broad searches and self-contained tasks whose intermediate output you do not need. The subagent sees none of this conversation: give it a complete prompt. Independent agent calls in one response run in parallel. With run_in_background it returns at once and you are notified when it finishes.\nAgent types:\n{}",
        types.join("\n")
    );
    let s = json!({ "type": "string" });
    let schema = json!({
        "type": "object",
        "properties": {
            "subagent_type": s,
            "description": { "type": "string", "description": "3-5 words" },
            "prompt": s,
            "run_in_background": { "type": "boolean" },
            "model": s,
        },
        "required": ["subagent_type", "description", "prompt"],
    });
    (desc, schema)
}
