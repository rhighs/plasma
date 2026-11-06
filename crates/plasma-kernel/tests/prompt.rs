use std::path::PathBuf;

use plasma_kernel::prompt::{BUDGET, Env, build, estimate};
use serde_json::json;

type Test = Result<(), Box<dyn std::error::Error>>;

fn empty(cwd: PathBuf) -> Env {
    Env {
        cwd,
        platform: "linux".into(),
        date: "2026-11-06".into(),
        git: false,
        session: "ses_test".into(),
        instructions: Vec::new(),
    }
}

fn prefix(env: &Env) -> String {
    let (desc, schema) = plasma_kernel::agent::spec(&plasma_kernel::agent::builtins());
    let tools = plasma_tools::all()
        .into_iter()
        .map(|t| json!({ "name": t.name, "description": t.description, "input_schema": t.schema }))
        .chain([json!({ "name": plasma_kernel::agent::NAME, "description": desc, "input_schema": schema })])
        .collect::<Vec<_>>();
    format!("{}{}", build(env), json!(tools))
}

#[test]
fn the_first_request_prefix_stays_within_the_budget() {
    let env = empty(PathBuf::from("/work/project"));
    let system = estimate(&build(&env));
    let total = estimate(&prefix(&env));
    println!("prefix: system {system} tokens, system + tools {total} tokens, budget {BUDGET}");
    assert!(system <= 1_200, "system prompt is {system} tokens");
    assert!(total <= BUDGET, "prefix is {total} tokens");
}

#[test]
fn the_prefix_is_byte_identical_for_the_same_env() {
    let env = empty(PathBuf::from("/work/project"));
    assert_eq!(prefix(&env), prefix(&env.clone()));
}

#[test]
fn the_session_id_is_the_trailing_block() {
    let mut env = empty(PathBuf::from("/work/project"));
    env.instructions = vec![(
        PathBuf::from("/work/project/AGENTS.md"),
        "Use tabs.\n".into(),
    )];
    let s = build(&env);
    assert!(s.ends_with("\n\nSession: ses_test"), "{s}");
    let other = build(&Env {
        session: "ses_other".into(),
        ..env
    });
    let head = s.len() - "ses_test".len();
    assert_eq!(s[..head], other[..head]);
}

#[test]
fn project_agents_md_wins_over_claude_md_and_is_inlined_verbatim() -> Test {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("AGENTS.md"), "Run cargo test.\n")?;
    std::fs::write(
        dir.path().join("CLAUDE.md"),
        "Ignored when AGENTS.md exists.\n",
    )?;
    std::fs::create_dir(dir.path().join(".git"))?;
    let env = Env::detect(dir.path(), "ses_1");
    assert!(env.git);
    assert!(
        env.instructions
            .iter()
            .any(|(p, t)| p.ends_with("AGENTS.md")
                && t == "Run cargo test.\n"
                && p.starts_with(dir.path()))
    );
    assert!(
        env.instructions
            .iter()
            .all(|(p, _)| !p.ends_with("CLAUDE.md"))
    );
    let s = build(&env);
    assert!(s.contains("git: yes"));
    assert!(s.contains("Run cargo test."));
    assert!(!s.contains("Ignored when AGENTS.md exists."));
    Ok(())
}

#[test]
fn claude_md_is_read_when_there_is_no_agents_md() -> Test {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("CLAUDE.md"), "Prefer small commits.\n")?;
    let env = Env::detect(dir.path(), "ses_1");
    assert!(!env.git);
    assert!(build(&env).contains("Prefer small commits."));
    Ok(())
}
