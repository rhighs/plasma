use std::fs;
use std::path::{Path, PathBuf};

use plasma_kernel::prompt::{BUDGET, Env, build, estimate};

type Test = Result<(), Box<dyn std::error::Error>>;

// Set HOME only in the child. Parallel tests never read or change the user's rules.
fn isolated_home(test: &str) -> Result<Option<PathBuf>, Box<dyn std::error::Error>> {
    const FIXTURE: &str = "PLASMA_PROMPT_TEST_HOME";
    if let Some(home) = std::env::var_os(FIXTURE) {
        return Ok(Some(PathBuf::from(home).canonicalize()?));
    }
    let temp = tempfile::tempdir()?;
    let output = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", test])
        .env(FIXTURE, temp.path())
        .env("HOME", temp.path())
        .env("USERPROFILE", temp.path())
        .output()?;
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(None)
}

fn git_dir(path: &Path, head: &str) -> std::io::Result<()> {
    fs::create_dir_all(path.join("objects"))?;
    fs::create_dir_all(path.join("refs"))?;
    fs::write(path.join("HEAD"), head)
}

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

#[cfg(unix)]
#[test]
fn project_agents_md_is_inlined_verbatim() -> Test {
    if isolated_home("project_agents_md_is_inlined_verbatim")?.is_none() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("AGENTS.md"), "Run cargo test.\n")?;
    git_dir(&dir.path().join(".git"), "ref: refs/heads/main\n")?;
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
    if isolated_home("no_project_instructions_without_agents_md")?.is_none() {
        return Ok(());
    }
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
    if isolated_home("a_project_plasma_folder_overrides_and_appends_from_a_subdirectory")?.is_none()
    {
        return Ok(());
    }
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
    assert!(s.contains("Answer in Italian."));
    #[cfg(unix)]
    {
        let rules = s.find("Root rules.").ok_or("AGENTS.md missing")?;
        let append = s.find("Answer in Italian.").ok_or("APPEND.md missing")?;
        assert!(rules < append);
    }
    Ok(())
}

#[test]
fn nested_plasma_layers_stack_outermost_first_and_the_innermost_system_wins() -> Test {
    if isolated_home("nested_plasma_layers_stack_outermost_first_and_the_innermost_system_wins")?
        .is_none()
    {
        return Ok(());
    }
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

#[cfg(unix)]
#[test]
fn agents_load_global_then_repo_to_cwd_before_append() -> Test {
    let Some(home) = isolated_home("agents_load_global_then_repo_to_cwd_before_append")? else {
        return Ok(());
    };
    let repo = home.join("parent/repo");
    let src = repo.join("src");
    let cwd = src.join("deep");
    fs::create_dir_all(&cwd)?;
    fs::create_dir(home.join(".plasma"))?;
    git_dir(&repo.join(".git"), "ref: refs/heads/main\n")?;
    fs::create_dir(src.join(".plasma"))?;
    fs::write(home.join(".plasma/AGENTS.md"), "Global rules.")?;
    fs::write(home.join(".plasma/APPEND.md"), "Global append.")?;
    fs::write(home.join("parent/AGENTS.md"), "Above the repo.")?;
    fs::write(repo.join("AGENTS.md"), "Repo rules.")?;
    fs::write(src.join("AGENTS.md"), "Src rules.")?;
    fs::write(cwd.join("AGENTS.md"), "Cwd rules.")?;
    fs::write(src.join(".plasma/APPEND.md"), "Src append.")?;
    fs::write(src.join(".plasma/SYSTEM.md"), "Use this system prompt.")?;

    let env = Env::detect(&cwd)?;
    assert_eq!(plasma_kernel::prompt::root(&cwd), src);
    let instructions: Vec<_> = env
        .instructions
        .iter()
        .map(|(_, text)| text.as_str())
        .collect();
    assert_eq!(
        instructions,
        [
            "Global rules.",
            "Repo rules.",
            "Src rules.",
            "Cwd rules.",
            "Global append.",
            "Src append."
        ]
    );
    let prompt = build(&env);
    assert!(prompt.starts_with("Use this system prompt."));
    assert!(prompt.contains("# ~/.plasma/AGENTS.md\nGlobal rules."));
    assert!(prompt.contains("# AGENTS.md\nCwd rules."));
    Ok(())
}

#[cfg(unix)]
#[test]
fn nonrepo_agents_load_only_the_recognized_project_root_and_cwd() -> Test {
    if isolated_home("nonrepo_agents_load_only_the_recognized_project_root_and_cwd")?.is_none() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let cwd = root.join("middle/nested");
    fs::create_dir_all(&cwd)?;
    fs::create_dir(root.join(".plasma"))?;
    fs::write(root.join("AGENTS.md"), "Nonrepo root rules.")?;
    fs::write(root.join("middle/AGENTS.md"), "Middle rules.")?;
    fs::write(cwd.join("AGENTS.md"), "Nonrepo cwd rules.")?;
    let env = Env::detect(&cwd)?;
    let local: Vec<_> = env
        .instructions
        .iter()
        .filter(|(p, _)| p.starts_with(&root))
        .collect();
    assert!(!env.git);
    assert_eq!(
        local,
        [
            &(root.join("AGENTS.md"), "Nonrepo root rules.".into()),
            &(cwd.join("AGENTS.md"), "Nonrepo cwd rules.".into())
        ]
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn canonical_agents_are_loaded_once_without_leaving_the_checkout() -> Test {
    if isolated_home("canonical_agents_are_loaded_once_without_leaving_the_checkout")?.is_none() {
        return Ok(());
    }
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir()?;
    let parent = dir.path().canonicalize()?;
    let repo = parent.join("repo");
    let middle = repo.join("middle");
    let cwd = middle.join("leaf");
    fs::create_dir_all(&cwd)?;
    git_dir(&repo.join(".git"), "ref: refs/heads/main\n")?;
    fs::write(repo.join("AGENTS.md"), "Shared rules.")?;
    fs::write(parent.join("outside.md"), "Do not load.")?;
    symlink(repo.join("AGENTS.md"), middle.join("AGENTS.md"))?;
    symlink(parent.join("outside.md"), cwd.join("AGENTS.md"))?;
    let alias = parent.join("alias");
    symlink(&cwd, &alias)?;
    let env = Env::detect(&alias)?;
    let local: Vec<_> = env
        .instructions
        .iter()
        .filter(|(p, _)| p.starts_with(&parent))
        .collect();
    assert_eq!(local, [&(repo.join("AGENTS.md"), "Shared rules.".into())]);
    Ok(())
}

#[cfg(unix)]
#[test]
fn agents_skip_oversized_files_and_share_a_byte_budget() -> Test {
    if isolated_home("agents_skip_oversized_files_and_share_a_byte_budget")?.is_none() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let repo = dir.path().canonicalize()?;
    let first = repo.join("large/blank/invalid/first");
    let cwd = first.join("second/leaf");
    fs::create_dir_all(&cwd)?;
    git_dir(&repo.join(".git"), "ref: refs/heads/main\n")?;
    fs::File::create(repo.join("AGENTS.md"))?.set_len(1024 * 1024)?;
    fs::write(repo.join("large/AGENTS.md"), "x".repeat(8 * 1024))?;
    fs::write(repo.join("large/blank/AGENTS.md"), " ".repeat(8 * 1024))?;
    fs::write(
        repo.join("large/blank/invalid/AGENTS.md"),
        vec![0xff; 8 * 1024],
    )?;
    fs::write(first.join("AGENTS.md"), "y".repeat(7 * 1024))?;
    fs::write(first.join("second/AGENTS.md"), "z".repeat(2 * 1024))?;
    fs::write(cwd.join("AGENTS.md"), "Small rules.")?;
    let env = Env::detect(&cwd)?;
    let local: Vec<_> = env
        .instructions
        .iter()
        .filter_map(|(p, t)| Some((p.strip_prefix(&repo).ok()?, t.len())))
        .collect();
    assert_eq!(
        local,
        [
            ("large/AGENTS.md", 8 * 1024),
            ("large/blank/invalid/first/AGENTS.md", 7 * 1024),
            ("large/blank/invalid/first/second/leaf/AGENTS.md", 12),
        ]
        .map(|(p, len)| (std::path::Path::new(p), len))
    );
    Ok(())
}

#[test]
fn worktree_rules_start_at_the_checkout_not_the_gitdir() -> Test {
    if isolated_home("worktree_rules_start_at_the_checkout_not_the_gitdir")?.is_none() {
        return Ok(());
    }
    let dir = tempfile::tempdir()?;
    let parent = dir.path().canonicalize()?;
    let gitdir = parent.join("main/.git/worktrees/linked");
    let checkout = parent.join("linked");
    let cwd = checkout.join("src");
    git_dir(&parent.join("main/.git"), "ref: refs/heads/main\n")?;
    fs::create_dir_all(&gitdir)?;
    fs::write(gitdir.join("commondir"), "../..\n")?;
    fs::create_dir_all(&cwd)?;
    fs::write(gitdir.join("HEAD"), "ref: refs/heads/linked\n")?;
    fs::write(
        checkout.join(".git"),
        "gitdir: ../main/.git/worktrees/linked\n",
    )?;
    fs::write(parent.join("main/AGENTS.md"), "Main checkout rules.")?;
    fs::write(gitdir.join("AGENTS.md"), "Git metadata rules.")?;
    fs::write(checkout.join("AGENTS.md"), "Linked checkout rules.")?;
    fs::write(cwd.join("AGENTS.md"), "Linked cwd rules.")?;
    let env = Env::detect(&cwd)?;
    assert!(env.git);
    let place = plasma_kernel::prompt::place(&cwd);
    assert_eq!(place["root"], serde_json::json!(checkout));
    assert_eq!(place["branch"], "linked");
    #[cfg(unix)]
    {
        let local: Vec<_> = env
            .instructions
            .iter()
            .filter(|(p, _)| p.starts_with(&parent))
            .map(|(_, t)| t.as_str())
            .collect();
        assert_eq!(local, ["Linked checkout rules.", "Linked cwd rules."]);
    }
    Ok(())
}

#[test]
fn bogus_nested_git_markers_do_not_hide_the_checkout() -> Test {
    if isolated_home("bogus_nested_git_markers_do_not_hide_the_checkout")?.is_none() {
        return Ok(());
    }
    let temp = tempfile::tempdir()?;
    let repo = temp.path().canonicalize()?;
    let middle = repo.join("nested");
    let cwd = middle.join("src");
    fs::create_dir_all(&cwd)?;
    git_dir(&repo.join(".git"), &format!("{}\n", "ab".repeat(20)))?;
    git_dir(&middle.join(".git"), "ref: refs/heads/../bogus\n")?;
    fs::write(cwd.join(".git"), "gitdir: ../missing\n")?;
    fs::write(repo.join("AGENTS.md"), "Outer checkout rules.")?;
    fs::write(middle.join("AGENTS.md"), "Nested rules.")?;
    let env = Env::detect(&cwd)?;
    assert!(env.git);
    let place = plasma_kernel::prompt::place(&cwd);
    assert_eq!(place["root"], serde_json::json!(repo));
    assert!(place.get("branch").is_none());
    #[cfg(unix)]
    assert_eq!(
        env.instructions
            .iter()
            .map(|(_, t)| t.as_str())
            .collect::<Vec<_>>(),
        ["Outer checkout rules.", "Nested rules."]
    );
    Ok(())
}

#[cfg(not(unix))]
#[test]
fn direct_rules_are_skipped_without_a_safe_scoped_open() -> Test {
    let Some(home) = isolated_home("direct_rules_are_skipped_without_a_safe_scoped_open")? else {
        return Ok(());
    };
    let repo = home.join("project");
    git_dir(&repo.join(".git"), "ref: refs/heads/main\n")?;
    fs::create_dir(home.join(".plasma"))?;
    fs::write(home.join(".plasma/AGENTS.md"), "Global direct rules.")?;
    fs::write(repo.join("AGENTS.md"), "Project direct rules.")?;
    fs::write(home.join(".plasma/APPEND.md"), "Global append.")?;
    let env = Env::detect(&repo)?;
    assert_eq!(
        env.instructions,
        [(home.join(".plasma/APPEND.md"), "Global append.".into())]
    );
    Ok(())
}

#[test]
fn two_hundred_skills_add_a_skill_tool_within_one_percent_of_a_200k_window() -> Test {
    let env = empty(PathBuf::from("/work/project"));
    let skills = (0..200)
        .map(|i| {
            let name = format!("team-skill-{i:03}");
            let src = format!(
                "---\ndescription: {}\n---\nBody.",
                "What it does and when to use it. ".repeat(10)
            );
            plasma_kernel::skill::parse(&src, std::path::Path::new("/x"), &name)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let budget = 200_000 / 25;
    let (description, schema) = plasma_kernel::skills::spec(skills.iter(), budget);
    let tool =
        serde_json::json!({ "name": "skill", "description": description, "input_schema": schema });
    let base = estimate(&prefix(&env));
    let added = estimate(&tool.to_string());
    let names = description.matches("\n- team-skill-").count();
    println!("skill tool with 200 skills: {added} tokens on a {base}-token prefix");
    assert_eq!(names, 200, "every name stays listed");
    assert!(
        description.contains("\n- team-skill-000: What it does"),
        "{description}"
    );
    assert!(
        description.ends_with("\n- team-skill-199"),
        "late skills keep only their names"
    );
    assert!(description.len() <= budget, "{} chars", description.len());
    assert!(added <= 2_100, "the skill tool is {added} tokens");
    Ok(())
}

#[test]
fn the_fixed_text_of_the_skill_tool_stays_short() {
    let (bare, _) = plasma_kernel::skills::spec(std::iter::empty(), 0);
    assert!(
        estimate(&bare) <= 30,
        "the fixed text is {} tokens",
        estimate(&bare)
    );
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
