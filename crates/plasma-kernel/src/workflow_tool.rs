//! The `workflow` tool: a model-authored script run through `plasma-workflow`
//! in the background. A prompt that says `cascade` opts its turn in; no other
//! turn is offered the tool or told about it.

use std::collections::HashSet;
use std::path::Path;

use plasma_provider::Tool;
use plasma_tools::{Ctx, Error as ToolError, Output};
use plasma_workflow as wf;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::workflow::Mode;
use crate::{Kernel, id};

pub(crate) const NAME: &str = "workflow";

pub(crate) const NOTE: &str = "The user opted into multi-agent orchestration for this turn. \
Use the `workflow` tool when the task benefits from it, and load the `cascade` skill before writing a script. \
State the expected size (agents, rough duration) in one line before launching.";

/// Whether `text` holds the whole word `cascade`, in any case.
pub(crate) fn opts_in(text: &str) -> bool {
    const WORD: &str = "cascade";
    let lower = text.to_ascii_lowercase();
    let word = |c: char| c.is_alphanumeric() || c == '_';
    lower.match_indices(WORD).any(|(i, _)| {
        !lower[..i].chars().next_back().is_some_and(word)
            && !lower[i + WORD.len()..].chars().next().is_some_and(word)
    })
}

pub(crate) fn spec() -> Tool {
    Tool {
        name: NAME.to_owned(),
        description: "Run a JavaScript workflow of subagents in the background. Returns the run id and script path; the result arrives as a notification. Give exactly one of script, script_path or name. resume_from replays the finished agents of an earlier run of this session.".to_owned(),
        schema: json!({
            "type": "object",
            "properties": {
                "script": {"type": "string", "description": "Inline script"},
                "script_path": {"type": "string", "description": "Script file, e.g. one returned by an earlier call"},
                "name": {"type": "string", "description": "Saved or built-in workflow"},
                "args": {"description": "Value of `args` in the script"},
                "resume_from": {"type": "string", "description": "Run id"}
            },
            "additionalProperties": false
        }),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    script: Option<String>,
    script_path: Option<String>,
    name: Option<String>,
    args: Option<Value>,
    resume_from: Option<String>,
}

/// Reads a script the model named: a path under the session directory or its
/// own save directory, once links are followed. Anything else, a missing file
/// included, fails the same way, so the error says nothing about the disk.
async fn read_script(
    dir: &Path,
    saved: &Path,
    p: &str,
) -> Result<(std::path::PathBuf, String), ToolError> {
    let denied = || ToolError::Args("script_path is not allowed or not found".into());
    let mut roots = Vec::new();
    for r in [dir, saved] {
        roots.extend(tokio::fs::canonicalize(r).await.ok());
    }
    let path = tokio::fs::canonicalize(dir.join(p))
        .await
        .map_err(|_| denied())?;
    if !roots.iter().any(|r| path.starts_with(r)) {
        return Err(denied());
    }
    let src = tokio::fs::read_to_string(&path)
        .await
        .map_err(|_| denied())?;
    Ok((path, src))
}

impl Kernel {
    /// Whether the session's running turn opted in to workflows.
    pub(crate) fn opted(&self, sid: &str) -> bool {
        self.runs().get(sid).is_some_and(|r| r.cascade)
    }

    pub(crate) async fn workflow_tool(
        &self,
        sid: &str,
        input: &Value,
        ctx: &Ctx,
    ) -> Result<Output, ToolError> {
        let fail = |e: crate::Error| ToolError::Failed(e.to_string());
        let args_err = |m: &str| ToolError::Args(m.to_owned());
        let inp: Input =
            serde_json::from_value(input.clone()).map_err(|e| ToolError::Args(e.to_string()))?;
        let s = self.session(sid).map_err(fail)?;
        if s.parent_id.is_some() {
            return Err(ToolError::Denied("tool not available to this agent".into()));
        }
        let dir = Path::new(&s.directory);
        let (script, mut path, source) = match (&inp.script, &inp.script_path, &inp.name) {
            (Some(src), None, None) => (
                wf::parse(src).map_err(ToolError::Args)?,
                None,
                wf::Source::Dynamic,
            ),
            (None, Some(p), None) => {
                let saved = self.inner.dir.join("workflows").join(sid);
                let (path, src) = read_script(dir, &saved, p).await?;
                (
                    wf::parse(&src).map_err(ToolError::Args)?,
                    Some(path),
                    wf::Source::Dynamic,
                )
            }
            (None, None, Some(n)) => {
                let (defs, _) = Self::workflow_defs(dir);
                let d = defs
                    .into_iter()
                    .find(|d| &d.script.meta.name == n)
                    .ok_or_else(|| ToolError::Args(format!("no workflow named {n}")))?;
                (d.script, d.path, d.source)
            }
            _ => return Err(args_err("give exactly one of script, script_path or name")),
        };
        let replay = match &inp.resume_from {
            Some(run) => self.replay_of(sid, run).await?,
            None => Vec::new(),
        };
        let m = &script.meta;
        let mut subject = format!("{}: {}", m.name, m.description);
        if !m.phases.is_empty() {
            let titles: Vec<&str> = m.phases.iter().map(|p| p.title.as_str()).collect();
            subject.push_str(&format!(" (phases: {})", titles.join(", ")));
        }
        let from = match (&inp.script, &path) {
            (Some(_), _) => "inline".to_owned(),
            (_, Some(p)) => p.display().to_string(),
            _ => "builtin".to_owned(),
        };
        let hash: String = wf::digest(&script.source).chars().take(12).collect();
        subject.push_str(&format!(" {from} sha256:{hash}"));
        plasma_tools::permit(ctx, NAME, &subject).await?;
        if inp.script.is_some() {
            let dir = self.inner.dir.join("workflows").join(sid);
            let file = dir.join(format!("{}.js", id("wfs")));
            tokio::fs::create_dir_all(&dir)
                .await
                .map_err(|e| ToolError::Failed(e.to_string()))?;
            tokio::fs::write(&file, &script.source)
                .await
                .map_err(|e| ToolError::Failed(e.to_string()))?;
            path = Some(file);
        }
        let (name, phases) = (m.name.clone(), m.phases.clone());
        let detail = self
            .launch_workflow(
                sid,
                wf::Def {
                    source,
                    path: path.clone(),
                    script,
                },
                None,
                inp.args,
                replay,
                Mode::Cascade,
            )
            .await
            .map_err(fail)?;
        Ok(Output {
            text: json!({
                "run_id": detail.run.id,
                "script_path": path.map(|p| p.display().to_string()),
                "name": name,
                "phases": phases,
            })
            .to_string(),
            ..Output::default()
        })
    }

    /// The finished calls of `run`, for a new run to open its journal with.
    async fn replay_of(&self, sid: &str, run: &str) -> Result<Vec<(String, Value)>, ToolError> {
        let missing = || ToolError::Args(format!("no run {run} in this session"));
        let id = run.to_owned();
        let h = self
            .query(move |r| Ok(r.aggregate(&id)?))
            .await
            .map_err(|e| ToolError::Failed(e.to_string()))?;
        let start = wf::Start::from_history(&h, 1).map_err(|_| missing())?;
        if start.session_id != sid {
            return Err(missing());
        }
        if wf::fold(&h).is_some_and(|d| d.run.status == wf::Status::Running) {
            return Err(ToolError::Args(format!("run {run} is still running")));
        }
        let key = |e: &plasma_store::Event| e.data["key"].as_str().unwrap_or_default().to_owned();
        let done: HashSet<String> = h
            .iter()
            .filter(|e| {
                matches!(
                    e.kind.as_str(),
                    wf::kind::STEP_FINISHED | wf::kind::EFFECT_FINISHED
                )
            })
            .map(key)
            .collect();
        Ok(h.iter()
            .filter(|e| {
                matches!(
                    e.kind.as_str(),
                    wf::kind::STEP_STARTED
                        | wf::kind::STEP_TASK
                        | wf::kind::STEP_FINISHED
                        | wf::kind::EFFECT_STARTED
                        | wf::kind::EFFECT_FINISHED
                ) && done.contains(&key(e))
            })
            .map(|e| (e.kind.clone(), e.data.clone()))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::opts_in;

    #[test]
    fn the_keyword_is_a_whole_word_in_any_case() {
        for yes in [
            "cascade",
            "Cascade this",
            "please CASCADE.",
            "cascade: go",
            "(cascade)",
            "run a cascade-style review",
            "ünï cascade",
        ] {
            assert!(opts_in(yes), "{yes}");
        }
        for no in [
            "",
            "cascading",
            "cascades",
            "uncascade",
            "cascade_x",
            "xcascade",
            "cascadeé",
        ] {
            assert!(!opts_in(no), "{no}");
        }
    }
}
