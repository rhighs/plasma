use std::path::PathBuf;

use plasma_kernel::prompt::{BUDGET, Env, build, estimate};

type Test = Result<(), Box<dyn std::error::Error>>;

fn empty(cwd: PathBuf) -> Env {
    Env {
        cwd,
        platform: "linux".into(),
        date: "2026-11-06".into(),
        git: false,
        base: None,
        instructions: Vec::new(),
        wording: Default::default(),
    }
}

fn prefix(env: &Env) -> String {
    let web = plasma_tools::Web::new(false, Some(plasma_tools::Search::exa(None)));
    plasma_kernel::prompt::prefix(&build(env), &web)
}

#[test]
fn the_first_request_prefix_stays_within_the_budget() {
    let env = empty(PathBuf::from("/work/project"));
    let system = estimate(&build(&env));
    let total = estimate(&prefix(&env));
    println!("prefix: system {system} tokens, system + tools {total} tokens, budget {BUDGET}");
    assert!(system <= 390, "system prompt is {system} tokens");
    assert!(total <= BUDGET, "prefix is {total} tokens");
}

#[test]
fn implementation_requests_have_a_stopping_point_for_search() {
    let prompt = build(&empty(PathBuf::from("/work/project")));
    assert!(prompt.contains("Search until you can name the next edit, then make it"));
}

#[test]
fn the_prefix_is_byte_identical_for_the_same_env() {
    let env = empty(PathBuf::from("/work/project"));
    assert_eq!(prefix(&env), prefix(&env.clone()));
}

#[test]
fn the_date_is_the_trailing_block_and_instructions_name_their_file_relative_to_cwd() {
    let mut env = empty(PathBuf::from("/work/project"));
    env.instructions = vec![(
        PathBuf::from("/work/project/AGENTS.md"),
        "Use tabs.\n".into(),
    )];
    let s = build(&env);
    assert!(
        s.ends_with("\n\n# AGENTS.md\nUse tabs.\n\ndate: 2026-11-06"),
        "{s}"
    );
    let other = build(&Env {
        date: "2026-11-07".into(),
        ..env
    });
    let head = s.len() - "2026-11-06".len();
    assert_eq!(s[..head], other[..head]);
}

#[test]
fn project_agents_md_is_inlined_verbatim() -> Test {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("AGENTS.md"), "Run cargo test.\n")?;
    std::fs::create_dir(dir.path().join(".git"))?;
    let env = Env::detect(dir.path())?;
    assert!(env.git);
    assert!(
        env.instructions
            .iter()
            .any(|(p, t)| p.ends_with("AGENTS.md")
                && t == "Run cargo test.\n"
                && p.starts_with(dir.path()))
    );
    let s = build(&env);
    assert!(s.contains("git: yes"));
    assert!(s.contains("Run cargo test."));
    Ok(())
}

#[test]
fn no_project_instructions_without_agents_md() -> Test {
    let dir = tempfile::tempdir()?;
    let env = Env::detect(dir.path())?;
    assert!(!env.git);
    assert!(
        env.instructions
            .iter()
            .all(|(p, _)| !p.starts_with(dir.path()))
    );
    Ok(())
}

#[test]
fn a_project_plasma_folder_overrides_and_appends_from_a_subdirectory() -> Test {
    let dir = tempfile::tempdir()?;
    let sub = dir.path().join("src/deep");
    std::fs::create_dir_all(&sub)?;
    std::fs::create_dir(dir.path().join(".plasma"))?;
    std::fs::write(dir.path().join("AGENTS.md"), "Root rules.\n")?;
    std::fs::write(
        dir.path().join(".plasma/SYSTEM.md"),
        "You are a reviewer.\n",
    )?;
    std::fs::write(dir.path().join(".plasma/APPEND.md"), "Answer in Italian.\n")?;
    let env = Env::detect(&sub)?;
    assert_eq!(plasma_kernel::prompt::root(&sub), dir.path());
    let s = build(&env);
    assert!(s.starts_with("You are a reviewer."));
    assert!(!s.contains("You are Plasma"));
    assert!(s.contains(&format!("cwd: {}", sub.display())));
    let rules = s.find("Root rules.").ok_or("AGENTS.md missing")?;
    let append = s.find("Answer in Italian.").ok_or("APPEND.md missing")?;
    assert!(rules < append);
    Ok(())
}

#[test]
fn nested_plasma_layers_stack_outermost_first_and_the_innermost_system_wins() -> Test {
    let dir = tempfile::tempdir()?;
    let outer = dir.path().join("work");
    let inner = outer.join("repo");
    let cwd = inner.join("src");
    std::fs::create_dir_all(&cwd)?;
    std::fs::create_dir_all(outer.join(".plasma"))?;
    std::fs::create_dir_all(inner.join(".plasma"))?;
    std::fs::write(outer.join(".plasma/SYSTEM.md"), "Outer system.\n")?;
    std::fs::write(outer.join(".plasma/APPEND.md"), "Outer append.\n")?;
    std::fs::write(inner.join(".plasma/SYSTEM.md"), "Inner system.\n")?;
    std::fs::write(inner.join(".plasma/APPEND.md"), "Inner append.\n")?;
    let layers = plasma_kernel::prompt::layers(&cwd);
    assert!(layers.ends_with(&[outer.join(".plasma"), inner.join(".plasma")]));
    assert_eq!(plasma_kernel::prompt::root(&cwd), inner);
    let s = build(&Env::detect(&cwd)?);
    assert!(s.starts_with("Inner system."));
    assert!(!s.contains("Outer system."));
    let o = s.find("Outer append.").ok_or("outer APPEND.md missing")?;
    let i = s.find("Inner append.").ok_or("inner APPEND.md missing")?;
    assert!(o < i);
    Ok(())
}

#[test]
fn two_hundred_skills_add_a_bounded_skill_tool_to_the_prefix() {
    let env = empty(PathBuf::from("/work/project"));
    let names: Vec<String> = (0..200).map(|i| format!("team-skill-{i:03}")).collect();
    let (description, schema) = plasma_kernel::skills::spec(names.iter().map(String::as_str));
    let tool =
        serde_json::json!({ "name": "skill", "description": description, "input_schema": schema });
    let base = estimate(&prefix(&env));
    let added = estimate(&tool.to_string());
    println!("skill tool with 200 skills: {added} tokens on a {base}-token prefix");
    assert!(
        description.ends_with("team-skill-049 …and 150 more."),
        "{description}"
    );
    assert!(added <= 300, "the skill tool is {added} tokens");
}

#[test]
fn wording_layers_merge_reload_and_reject_invalid_values() -> Result<(), Box<dyn std::error::Error>>
{
    use plasma_kernel::wording::{Detail, Register, Wording};
    let dir = tempfile::tempdir()?;
    let global = dir.path().join("global");
    let project = dir.path().join("project");
    std::fs::create_dir_all(&global)?;
    std::fs::create_dir_all(&project)?;
    let layers = vec![global.clone(), project.clone()];
    assert_eq!(Wording::load(&layers)?, Wording::default());
    std::fs::write(
        global.join("config.toml"),
        "[wording]\nregister = \"formal\"\ndetail = \"normal\"\n",
    )?;
    std::fs::write(
        project.join("config.toml"),
        "[wording]\ndetail = \"detailed\"\n",
    )?;
    let wording = Wording::load(&layers)?;
    assert_eq!(wording.register, Register::Formal);
    assert_eq!(wording.detail, Detail::Detailed);
    let mut env = empty(dir.path().to_owned());
    env.wording = wording;
    let text = build(&env);
    assert!(text.contains("# Wording"));
    assert!(text.contains("professional, measured"));
    assert!(text.contains("implementation and verification details"));
    assert!(!text.contains("End every turn with a short recap"));
    std::fs::write(
        project.join("config.toml"),
        "[wording]\ndetail = \"short\"\n",
    )?;
    assert_eq!(Wording::load(&layers)?.detail, Detail::Short);
    std::fs::write(
        project.join("config.toml"),
        "[wording]\ndetail = \"shrot\"\n",
    )?;
    let error = Wording::load(&layers)
        .err()
        .ok_or("invalid detail must fail")?;
    assert!(error.contains("shrot"));
    assert!(error.contains(&project.join("config.toml").display().to_string()));
    Ok(())
}
