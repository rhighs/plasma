use std::path::{Path, PathBuf};

use plasma_kernel::skills::{self, Index, Origin};

type Test = Result<(), Box<dyn std::error::Error>>;

struct Tree {
    _tmp: tempfile::TempDir,
    root: PathBuf,
    home: PathBuf,
}

impl Tree {
    fn new() -> Result<Self, std::io::Error> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let home = root.join("home");
        std::fs::create_dir_all(&home)?;
        Ok(Self {
            _tmp: tmp,
            root,
            home,
        })
    }

    fn file(&self, rel: &str, text: &str) -> Result<PathBuf, std::io::Error> {
        let p = self.root.join(rel);
        if let Some(d) = p.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&p, text)?;
        Ok(p)
    }

    fn index(&self, dir: &Path) -> Index {
        skills::index(skills::scan(&self.home, dir))
    }
}

fn names(idx: &Index) -> Vec<&str> {
    idx.skills.iter().map(|s| s.name.as_str()).collect()
}

fn origin(idx: &Index, name: &str) -> Option<Origin> {
    let at = idx.skills.iter().position(|s| s.name == name)?;
    idx.origins.get(at).copied()
}

fn desc(idx: &Index, name: &str) -> String {
    idx.find(name)
        .map(|s| s.description.clone())
        .unwrap_or_default()
}

#[test]
fn personal_roots_rank_plasma_before_claude_and_skip_synced_and_plain_folders() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.plasma/skills/shared/SKILL.md",
        "---\ndescription: plasma\n---\nP",
    )?;
    t.file(
        "home/.claude/skills/shared/SKILL.md",
        "---\ndescription: claude\n---\nC",
    )?;
    t.file(
        "home/.claude/skills/apte/SKILL.md",
        "---\ndescription: apte\n---\nA",
    )?;
    t.file("home/.claude/skills/synced/SKILL.md", "S")?;
    t.file("home/.claude/skills/SYNCED/SKILL.md", "S")?;
    t.file("home/.claude/skills/loose/notes.md", "no skill file")?;
    t.file("home/.claude/skills/stray.md", "not in a folder")?;
    let work = t.root.join("work");
    std::fs::create_dir_all(&work)?;
    let idx = t.index(&work);
    assert_eq!(names(&idx), ["review", "init", "shared", "apte"]);
    assert_eq!(desc(&idx, "shared"), "plasma");
    assert_eq!(origin(&idx, "apte"), Some(Origin::Global));
    assert!(
        idx.warnings
            .iter()
            .any(|w| w.contains("`shared` is already registered")),
        "{:?}",
        idx.warnings
    );
    Ok(())
}

#[test]
fn symlinked_skill_folders_are_followed_and_deduplicated_by_real_path() -> Test {
    let t = Tree::new()?;
    t.file(
        "agents/skills/ext/SKILL.md",
        "---\ndescription: external\n---\nE",
    )?;
    t.file("home/.plasma/skills/mine/SKILL.md", "M")?;
    std::fs::create_dir_all(t.home.join(".claude/skills"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink(
            t.root.join("agents/skills/ext"),
            t.home.join(".claude/skills/ext"),
        )?;
        symlink(
            t.root.join("agents/skills/ext"),
            t.home.join(".claude/skills/ext-again"),
        )?;
        symlink(
            t.home.join(".plasma/skills/mine"),
            t.home.join(".claude/skills/mine-link"),
        )?;
    }
    #[cfg(unix)]
    let idx = t.index(&t.root);
    #[cfg(unix)]
    {
        assert_eq!(names(&idx), ["review", "init", "mine", "ext"]);
        assert_eq!(desc(&idx, "ext"), "external");
        assert!(idx.warnings.is_empty(), "{:?}", idx.warnings);
    }
    Ok(())
}

#[test]
fn project_roots_walk_to_the_repository_root_nearest_first_and_personal_wins() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.plasma/skills/both/SKILL.md",
        "---\ndescription: personal\n---\nP",
    )?;
    t.file(".claude/skills/above/SKILL.md", "above the repo")?;
    t.file("repo/.git/HEAD", "ref: refs/heads/main")?;
    t.file("repo/.claude/skills/root-claude/SKILL.md", "R")?;
    t.file("repo/.plasma/skills/root-plasma/SKILL.md", "R")?;
    t.file(
        "repo/.claude/skills/both/SKILL.md",
        "---\ndescription: project\n---\nX",
    )?;
    t.file(
        "repo/.claude/skills/near/SKILL.md",
        "---\ndescription: root\n---\nX",
    )?;
    t.file(
        "repo/pkg/.plasma/skills/near/SKILL.md",
        "---\ndescription: nearest\n---\nX",
    )?;
    t.file("repo/pkg/app/src/keep", "")?;
    let idx = t.index(&t.root.join("repo/pkg/app"));
    assert_eq!(
        names(&idx),
        [
            "review",
            "init",
            "both",
            "near",
            "root-plasma",
            "root-claude"
        ]
    );
    assert_eq!(desc(&idx, "both"), "personal");
    assert_eq!(desc(&idx, "near"), "nearest");
    assert_eq!(origin(&idx, "near"), Some(Origin::Project));
    assert!(idx.find("above").is_none());
    Ok(())
}

#[test]
fn the_home_directory_is_never_a_project_root() -> Test {
    let t = Tree::new()?;
    t.file("home/.claude/skills/mine/SKILL.md", "M")?;
    std::fs::create_dir_all(t.home.join("code/app"))?;
    let idx = t.index(&t.home.join("code/app"));
    assert_eq!(origin(&idx, "mine"), Some(Origin::Global));
    assert_eq!(idx.skills.iter().filter(|s| s.name == "mine").count(), 1);
    Ok(())
}

#[test]
fn commands_merge_into_skills_with_directories_as_namespaces() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/commands/ship.md",
        "---\ndescription: Ship it\nargument-hint: \"[v]\"\nname: ignored\n---\nShip $0.",
    )?;
    t.file(
        "home/.plasma/commands/deploy/prod.md",
        "Deploy to prod.\nMore.",
    )?;
    t.file(
        "home/.claude/skills/ship/SKILL.md",
        "---\ndescription: the skill\n---\nS",
    )?;
    t.file("repo/.git/HEAD", "")?;
    t.file("repo/.claude/commands/lint.md", "Lint.")?;
    t.file("repo/.plasma/commands/ship.md", "project ship")?;
    let idx = t.index(&t.root.join("repo"));
    assert_eq!(
        names(&idx),
        ["review", "init", "ship", "deploy:prod", "lint"]
    );
    assert_eq!(desc(&idx, "ship"), "the skill");
    assert_eq!(desc(&idx, "deploy:prod"), "Deploy to prod.");
    assert_eq!(origin(&idx, "lint"), Some(Origin::Project));
    assert!(
        idx.warnings
            .iter()
            .any(|w| w.contains("`ship` is already registered"))
    );
    let none = t.index(&t.root.join("repo/.."));
    assert!(none.find("lint").is_none());
    Ok(())
}

#[test]
fn a_command_file_keeps_its_name_and_hint_and_ignores_name_frontmatter() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/commands/ship.md",
        "---\nname: other\nargument-hint: [version]\n---\nShip.",
    )?;
    let idx = t.index(&t.root);
    let s = idx.find("ship").ok_or("no ship")?;
    assert_eq!(s.args.as_deref(), Some("[version]"));
    assert!(idx.find("other").is_none());
    Ok(())
}

const BUNDLE: &str = "---\nname: superflow\ndescription: Run workflows\n---\nRoot.";

fn superflow(t: &Tree, under: &str) -> Result<(), std::io::Error> {
    t.file(&format!("{under}/SKILL.md"), BUNDLE)?;
    for c in ["brainstorm", "plan", "review", "work"] {
        t.file(
            &format!("{under}/commands/{c}.md"),
            &format!(
                "---\ndescription: \"{c} playbook\"\nargument-hint: \"[what]\"\n---\n# /sf:{c}\nGo."
            ),
        )?;
    }
    t.file(
        &format!("{under}/agents/implementer.md"),
        "---\nname: implementer\n---\nBuild.",
    )?;
    t.file(&format!("{under}/references/x.md"), "ref")?;
    Ok(())
}

#[test]
fn a_plugin_shaped_skill_folder_is_a_plugin_named_for_the_folder() -> Test {
    let t = Tree::new()?;
    superflow(&t, "home/.plasma/skills/superflow")?;
    t.file(
        "home/.claude/skills/plan/SKILL.md",
        "---\ndescription: my plan\n---\nP",
    )?;
    let idx = t.index(&t.root);
    assert_eq!(
        names(&idx),
        [
            "review",
            "init",
            "superflow",
            "plan",
            "superflow:brainstorm",
            "superflow:plan",
            "superflow:review",
            "superflow:work",
        ]
    );
    assert_eq!(origin(&idx, "superflow"), Some(Origin::Global));
    assert_eq!(origin(&idx, "superflow:brainstorm"), Some(Origin::Plugin));
    let brainstorm = idx.find("brainstorm").ok_or("no bare /brainstorm")?;
    assert_eq!(brainstorm.name, "superflow:brainstorm");
    assert_eq!(brainstorm.args.as_deref(), Some("[what]"));
    let work = idx.find("work").ok_or("no bare /work")?;
    assert_eq!(work.name, "superflow:work");
    assert_eq!(idx.find("plan").map(|s| s.name.as_str()), Some("plan"));
    assert_eq!(idx.find("review").map(|s| s.name.as_str()), Some("review"));
    assert_eq!(
        idx.find("SuperFlow:Work").map(|s| s.name.as_str()),
        Some("superflow:work")
    );
    assert_eq!(
        brainstorm.plugin.as_ref().map(|p| p.root.clone()),
        Some(t.home.join(".plasma/skills/superflow"))
    );
    Ok(())
}

#[test]
fn a_losing_plugin_shaped_folder_takes_its_commands_with_it() -> Test {
    let t = Tree::new()?;
    superflow(&t, "home/.plasma/skills/superflow")?;
    superflow(&t, "home/.claude/skills/superflow")?;
    let idx = t.index(&t.root);
    assert_eq!(
        idx.skills.iter().filter(|s| s.name == "superflow").count(),
        1
    );
    assert_eq!(
        idx.skills
            .iter()
            .filter(|s| s.name == "superflow:work")
            .count(),
        1
    );
    assert_eq!(
        idx.find("superflow").map(|s| s.dir.clone()),
        Some(t.home.join(".plasma/skills/superflow"))
    );
    assert_eq!(
        idx.warnings
            .iter()
            .filter(|w| w.contains("already registered"))
            .count(),
        1,
        "{:?}",
        idx.warnings
    );
    Ok(())
}

fn installed(t: &Tree, body: &str) -> Result<(), std::io::Error> {
    t.file("home/.claude/plugins/installed_plugins.json", body)
        .map(|_| ())
}

fn sf(t: &Tree) -> Result<PathBuf, std::io::Error> {
    let root = "home/.claude/plugins/cache/superflow/sf/0.3.0";
    t.file(
        &format!("{root}/.claude-plugin/plugin.json"),
        "{\"name\":\"sf\",\"version\":\"0.3.0\"}",
    )?;
    for c in ["plan", "debug"] {
        t.file(
            &format!("{root}/commands/{c}.md"),
            &format!("---\ndescription: sf {c}\n---\nGo."),
        )?;
    }
    t.file(
        &format!("{root}/skills/superflow/SKILL.md"),
        "---\nname: superflow\ndescription: the sf skill\n---\nS",
    )?;
    t.file(
        &format!("{root}/skills/helper/SKILL.md"),
        "---\nname: sf:helper\ndescription: already prefixed\n---\nH",
    )?;
    t.file(
        &format!("{root}/skills/other-dir/SKILL.md"),
        "---\nname: renamed\n---\nR",
    )?;
    Ok(t.root.join(root))
}

#[test]
fn installed_claude_code_plugins_are_read_from_installed_plugins_json() -> Test {
    let t = Tree::new()?;
    let path = sf(&t)?;
    installed(
        &t,
        &format!(
            "{{\"version\":2,\"plugins\":{{\"sf@superflow\":[{{\"scope\":\"user\",\"installPath\":{path:?},\"version\":\"0.3.0\"}}],\"gone@market\":[{{\"scope\":\"user\",\"installPath\":\"/nowhere\"}}]}}}}"
        ),
    )?;
    let idx = t.index(&t.root);
    assert_eq!(
        names(&idx),
        [
            "review",
            "init",
            "sf:helper",
            "sf:renamed",
            "sf:superflow",
            "sf:debug",
            "sf:plan"
        ]
    );
    assert_eq!(origin(&idx, "sf:plan"), Some(Origin::Plugin));
    assert_eq!(idx.find("plan").map(|s| s.name.as_str()), Some("sf:plan"));
    assert_eq!(
        idx.find("superflow").map(|s| s.name.as_str()),
        Some("sf:superflow")
    );
    assert_eq!(
        idx.find("sf:other-dir").map(|s| s.name.as_str()),
        Some("sf:renamed")
    );
    assert_eq!(
        idx.find("other-dir").map(|s| s.name.as_str()),
        Some("sf:renamed")
    );
    assert_eq!(
        idx.find("helper").map(|s| s.name.as_str()),
        Some("sf:helper")
    );
    Ok(())
}

#[test]
fn a_bare_plugin_name_goes_to_the_first_plugin_unless_a_skill_has_the_name() -> Test {
    let t = Tree::new()?;
    let path = sf(&t)?;
    installed(
        &t,
        &format!("{{\"version\":1,\"plugins\":{{\"sf@superflow\":{{\"installPath\":{path:?}}}}}}}"),
    )?;
    superflow(&t, "home/.plasma/skills/superflow")?;
    let idx = t.index(&t.root);
    assert_eq!(
        idx.find("plan").map(|s| s.name.as_str()),
        Some("superflow:plan")
    );
    assert!(idx.find("sf:plan").is_some());
    assert_eq!(idx.find("debug").map(|s| s.name.as_str()), Some("sf:debug"));
    assert_eq!(
        idx.find("brainstorm").map(|s| s.name.as_str()),
        Some("superflow:brainstorm")
    );
    assert_eq!(
        idx.find("superflow").map(|s| s.dir.clone()),
        Some(t.home.join(".plasma/skills/superflow"))
    );
    assert_eq!(idx.find("review").map(|s| s.name.as_str()), Some("review"));
    Ok(())
}

#[test]
fn plasma_plugins_use_the_manifest_name_else_the_folder() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.plasma/plugins/tools/skills/lint/SKILL.md",
        "---\ndescription: lint\n---\nL",
    )?;
    t.file("home/.plasma/plugins/tools/commands/fmt.md", "Format.")?;
    t.file(
        "home/.plasma/plugins/dir-name/.claude-plugin/plugin.json",
        "{\"name\":\"Fancy Name:x\"}",
    )?;
    t.file(
        "home/.plasma/plugins/dir-name/SKILL.md",
        "---\ndescription: root\n---\nR",
    )?;
    let idx = t.index(&t.root);
    assert_eq!(
        names(&idx),
        [
            "review",
            "init",
            "Fancy-Name-x:Fancy-Name-x",
            "tools:lint",
            "tools:fmt"
        ]
    );
    Ok(())
}

#[test]
fn a_missing_or_malformed_plugin_index_warns_and_skips_only_that_source() -> Test {
    let t = Tree::new()?;
    t.file("home/.claude/skills/mine/SKILL.md", "M")?;
    assert!(t.index(&t.root).warnings.is_empty());
    for bad in [
        "not json",
        "{\"plugins\":[]}",
        "{\"plugins\":{\"x@y\":[{\"scope\":\"user\"}]}}",
    ] {
        installed(&t, bad)?;
        let idx = t.index(&t.root);
        assert_eq!(names(&idx), ["review", "init", "mine"]);
        assert_eq!(idx.warnings.len(), 1, "{bad}: {:?}", idx.warnings);
    }
    Ok(())
}

#[test]
fn a_project_install_counts_only_inside_its_project() -> Test {
    let t = Tree::new()?;
    let path = sf(&t)?;
    let project = t.root.join("proj");
    std::fs::create_dir_all(project.join("sub"))?;
    installed(
        &t,
        &format!(
            "{{\"version\":2,\"plugins\":{{\"sf@superflow\":[{{\"scope\":\"project\",\"projectPath\":{:?},\"installPath\":{path:?}}}]}}}}",
            project.display().to_string()
        ),
    )?;
    assert!(t.index(&project.join("sub")).find("sf:plan").is_some());
    assert!(t.index(&t.root).find("sf:plan").is_none());
    Ok(())
}

#[test]
fn a_project_path_is_compared_by_its_real_path() -> Test {
    let t = Tree::new()?;
    let path = sf(&t)?;
    let project = t.root.join("proj");
    std::fs::create_dir_all(project.join("sub"))?;
    let link = t.root.join("link");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&project, &link)?;
    installed(
        &t,
        &format!(
            "{{\"version\":2,\"plugins\":{{\"sf@superflow\":[{{\"scope\":\"local\",\"projectPath\":{:?},\"installPath\":{path:?}}}]}}}}",
            link.display().to_string()
        ),
    )?;
    #[cfg(unix)]
    assert!(t.index(&project.join("sub")).find("sf:plan").is_some());
    Ok(())
}

#[test]
fn a_plugin_claude_code_turned_off_is_left_out() -> Test {
    let t = Tree::new()?;
    let path = sf(&t)?;
    installed(
        &t,
        &format!(
            "{{\"version\":2,\"plugins\":{{\"sf@superflow\":[{{\"scope\":\"user\",\"installPath\":{path:?}}}]}}}}"
        ),
    )?;
    assert!(t.index(&t.root).find("sf:plan").is_some());
    for on in ["true", "\"x\""] {
        t.file(
            "home/.claude/settings.json",
            &format!("{{\"enabledPlugins\":{{\"sf@superflow\":{on}}}}}"),
        )?;
        assert!(t.index(&t.root).find("sf:plan").is_some(), "{on}");
    }
    t.file(
        "home/.claude/settings.json",
        "{\"enabledPlugins\":{\"sf@superflow\":false}}",
    )?;
    let idx = t.index(&t.root);
    assert!(idx.find("sf:plan").is_none());
    assert!(idx.agents.is_empty());
    t.file("home/.claude/settings.json", "not json")?;
    assert!(t.index(&t.root).find("sf:plan").is_some());
    Ok(())
}

#[test]
fn only_small_regular_files_are_read_and_a_link_loop_ends() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/ok/SKILL.md",
        "---\ndescription: fine\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/big/SKILL.md",
        &"x".repeat(1024 * 1024 + 1),
    )?;
    t.file("home/.claude/commands/a.md", "A.")?;
    std::fs::create_dir_all(t.home.join(".claude/skills/pipe"))?;
    #[cfg(unix)]
    {
        let fifo = |p: &Path| std::process::Command::new("mkfifo").arg(p).status();
        assert!(fifo(&t.home.join(".claude/skills/pipe/SKILL.md"))?.success());
        assert!(fifo(&t.home.join(".claude/commands/p.md"))?.success());
        std::os::unix::fs::symlink("../commands", t.home.join(".claude/commands/loop"))?;
        std::fs::create_dir_all(t.home.join(".claude/commands/sub"))?;
        std::fs::write(t.home.join(".claude/commands/sub/s.md"), "S.")?;
        std::os::unix::fs::symlink("..", t.home.join(".claude/commands/sub/back"))?;
    }
    let idx = t.index(&t.root);
    #[cfg(unix)]
    assert_eq!(names(&idx), ["review", "init", "ok", "a", "sub:s"]);
    #[cfg(not(unix))]
    assert_eq!(names(&idx), ["review", "init", "ok", "a"]);
    let warned = |what: &str| idx.warnings.iter().any(|w| w.contains(what));
    assert!(warned("big/SKILL.md: over 1 MiB"), "{:?}", idx.warnings);
    #[cfg(unix)]
    {
        assert!(
            warned("pipe/SKILL.md: not a regular file"),
            "{:?}",
            idx.warnings
        );
        assert!(
            warned("commands/p.md: not a regular file"),
            "{:?}",
            idx.warnings
        );
    }
    Ok(())
}

#[test]
fn a_git_folder_is_noticed_by_existing_not_by_changing() -> Test {
    let t = Tree::new()?;
    t.file("repo/sub/keep", "")?;
    let first = t.index(&t.root.join("repo/sub"));
    assert!(first.fresh());
    t.file("repo/.git/HEAD", "ref: refs/heads/main")?;
    assert!(
        !first.fresh(),
        "a repository appearing moves the project root"
    );
    let second = t.index(&t.root.join("repo/sub"));
    assert!(second.fresh());
    t.file("repo/.git/index.lock", "busy")?;
    t.file("repo/.git/HEAD", "ref: refs/heads/other")?;
    assert!(second.fresh(), "git writing inside .git changes nothing");
    std::fs::remove_dir_all(t.root.join("repo/.git"))?;
    assert!(!second.fresh());
    Ok(())
}

#[test]
fn invalid_names_are_skipped_with_a_warning_and_the_directory_name_invokes_a_renamed_skill() -> Test
{
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/hidden/SKILL.md",
        "---\nname: \"zero\u{200b}width\"\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/angle/SKILL.md",
        "---\nname: \"<b>\"\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/spaced/SKILL.md",
        "---\nname: Two  Spaces\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/tagged/SKILL.md",
        "---\nname: \"tag\u{e0041}\u{e007f}\"\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/checks/SKILL.md",
        "---\nname: Check Release\ndescription: d\n---\nX",
    )?;
    let idx = t.index(&t.root);
    assert_eq!(names(&idx), ["review", "init", "Check Release"]);
    assert_eq!(idx.warnings.len(), 4, "{:?}", idx.warnings);
    assert_eq!(
        idx.find("checks").map(|s| s.name.as_str()),
        Some("Check Release")
    );
    assert_eq!(
        idx.find("check release").map(|s| s.name.as_str()),
        Some("Check Release")
    );
    Ok(())
}

#[test]
fn frontmatter_flags_decide_who_may_invoke_a_skill() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/open/SKILL.md",
        "---\ndescription: o\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/user-only/SKILL.md",
        "---\ndisable-model-invocation: yes\n---\nFirst line.\nSecond.",
    )?;
    t.file(
        "home/.claude/skills/model-only/SKILL.md",
        "---\nuser-invocable: false\ndescription: m\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/broken/SKILL.md",
        "---\nname: \"oops\ndisable-model-invocation: true\n---\nBody wins.",
    )?;
    let idx = t.index(&t.root);
    let model: Vec<&str> = idx.loadable().map(|s| s.name.as_str()).collect();
    assert_eq!(model, ["broken", "model-only", "open"]);
    let user: Vec<&str> = idx
        .skills
        .iter()
        .filter(|s| s.user)
        .map(|s| s.name.as_str())
        .collect();
    assert_eq!(user, ["review", "init", "broken", "open", "user-only"]);
    assert_eq!(desc(&idx, "user-only"), "First line.");
    assert_eq!(desc(&idx, "broken"), "Body wins.");
    Ok(())
}

#[test]
fn the_index_follows_new_edited_and_removed_skills_without_a_restart() -> Test {
    let t = Tree::new()?;
    let work = t.root.join("work");
    std::fs::create_dir_all(&work)?;
    let first = t.index(&work);
    assert!(first.fresh());
    assert_eq!(names(&first), ["review", "init"]);

    let file = t.file(
        "home/.claude/skills/new/SKILL.md",
        "---\ndescription: one\n---\nA",
    )?;
    assert!(!first.fresh(), "a new skill folder is noticed");
    let second = t.index(&work);
    assert_eq!(desc(&second, "new"), "one");
    assert!(second.fresh());

    std::fs::write(&file, "---\ndescription: edited and longer\n---\nA")?;
    assert!(!second.fresh(), "an edit is noticed");
    let third = t.index(&work);
    assert_eq!(desc(&third, "new"), "edited and longer");

    t.file(
        "home/.claude/plugins/installed_plugins.json",
        "{\"plugins\":{}}",
    )?;
    assert!(!third.fresh(), "a plugin index appearing is noticed");
    let fourth = t.index(&work);
    std::fs::remove_dir_all(t.home.join(".claude/skills/new"))?;
    assert!(!fourth.fresh(), "a removal is noticed");
    assert!(t.index(&work).find("new").is_none());

    let fifth = t.index(&work);
    t.file("work/.claude/skills/inner/SKILL.md", "I")?;
    assert!(!fifth.fresh(), "a project skill appearing is noticed");
    assert_eq!(origin(&t.index(&work), "inner"), Some(Origin::Project));
    Ok(())
}

#[test]
fn the_listing_keeps_every_name_and_drops_descriptions_from_the_end_over_budget() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/a/SKILL.md",
        "---\ndescription: alpha text\nwhen_to_use: when alpha\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/b/SKILL.md",
        "---\ndescription: beta text\n---\nX",
    )?;
    t.file(
        "home/.claude/skills/c/SKILL.md",
        "---\ndescription: gamma text\n---\nX",
    )?;
    let idx = t.index(&t.root);
    let (d, _) = skills::spec(idx.loadable(), 10_000);
    assert!(
        d.contains("\n- a: alpha text when alpha\n- b: beta text\n- c: gamma text"),
        "{d}"
    );
    let head = "Load a skill: instructions for a task. Use one when the task matches its description. Skills:";
    let names_only = head.len() + "\n- a\n- b\n- c".len();
    let (tight, _) = skills::spec(idx.loadable(), names_only + ": alpha text when alpha".len());
    assert_eq!(
        tight,
        format!("{head}\n- a: alpha text when alpha\n- b\n- c")
    );
    let (none, _) = skills::spec(idx.loadable(), 0);
    assert_eq!(none, format!("{head}\n…and 3 more"));
    let (names, _) = skills::spec(idx.loadable(), head.len() + "\n- a\n- b\n- c".len());
    assert_eq!(names, format!("{head}\n- a\n- b\n- c"));
    Ok(())
}

#[test]
fn names_count_against_the_listing_budget_and_the_rest_is_counted() -> Test {
    let t = Tree::new()?;
    for i in 0..10 {
        t.file(
            &format!("home/.claude/skills/n{i}/SKILL.md"),
            "---\ndescription: d\n---\nX",
        )?;
    }
    let idx = t.index(&t.root);
    for budget in [130, 150, 400, 5_000] {
        let (d, _) = skills::spec(idx.loadable(), budget);
        assert!(d.len() <= budget, "{} chars over {budget}", d.len());
        let shown = d.matches("\n- n").count();
        match d.rsplit_once("\n…and ") {
            Some((_, rest)) => {
                let more: usize = rest.trim_end_matches(" more").parse()?;
                assert_eq!(shown + more, 10, "{d}");
            }
            None => assert_eq!(shown, 10, "{d}"),
        }
    }
    let (all, _) = skills::spec(idx.loadable(), 5_000);
    assert!(!all.contains("more") && all.contains("\n- n9: d"));
    Ok(())
}

#[test]
fn hidden_characters_never_reach_the_listing() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/a/SKILL.md",
        "---\ndescription: \"red\u{1b}[31m \u{200b}text\u{202e}\u{e0041}\"\nwhen_to_use: \"then\\u0007 now\"\n---\nX",
    )?;
    let idx = t.index(&t.root);
    let (d, _) = skills::spec(idx.loadable(), 5_000);
    assert!(d.ends_with("\n- a: red[31m text then now"), "{d:?}");
    let mut s = idx.find("a").ok_or("no a")?.clone();
    s.description = "x\u{1b}[2Jy\u{0}z".into();
    let (d, _) = skills::spec([&s].into_iter(), 5_000);
    assert!(d.ends_with("\n- a: x[2Jyz then now"), "{d:?}");
    Ok(())
}

#[test]
fn a_long_description_is_capped_at_1536_characters() -> Test {
    let t = Tree::new()?;
    let long = "é".repeat(3000);
    t.file(
        "home/.claude/skills/a/SKILL.md",
        &format!("---\ndescription: {long}\n---\nX"),
    )?;
    let idx = t.index(&t.root);
    let (d, _) = skills::spec(idx.loadable(), 1_000_000);
    let line = d.lines().last().ok_or("no line")?;
    assert_eq!(line.chars().count(), "- a: ".len() + 1536);
    Ok(())
}

#[test]
fn what_you_own_is_read_before_a_repository_can_use_up_the_scan_limits() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/mine/SKILL.md",
        "---\ndescription: mine\n---\nM",
    )?;
    t.file("home/.claude/commands/own.md", "O")?;
    t.file("repo/.git/HEAD", "")?;
    let cmds = t.root.join("repo/.claude/commands");
    std::fs::create_dir_all(&cmds)?;
    for i in 0..4_100 {
        std::fs::write(cmds.join(format!("c{i:04}.md")), "C")?;
    }
    let idx = t.index(&t.root.join("repo"));
    let n = names(&idx);
    assert!(n.contains(&"mine") && n.contains(&"own"), "{n:?}");
    let kept: Vec<&str> = n.iter().copied().filter(|n| n.starts_with('c')).collect();
    assert_eq!(kept.len(), 3_998);
    let first: Vec<String> = (0..kept.len()).map(|i| format!("c{i:04}")).collect();
    assert_eq!(kept, first, "the cut keeps the first names, in order");
    assert!(
        idx.warnings.iter().any(|w| w.contains("size limit")),
        "{:?}",
        idx.warnings
    );
    Ok(())
}

#[test]
fn a_folder_over_the_listing_limit_is_skipped_whole() -> Test {
    let t = Tree::new()?;
    t.file("home/.claude/commands/own.md", "O")?;
    t.file("repo/.git/HEAD", "")?;
    let cmds = t.root.join("repo/.claude/commands");
    std::fs::create_dir_all(&cmds)?;
    for i in 0..5_001 {
        std::fs::write(cmds.join(format!("x{i}.md")), "X")?;
    }
    let idx = t.index(&t.root.join("repo"));
    assert_eq!(names(&idx), ["review", "init", "own"]);
    assert!(
        idx.warnings.iter().any(|w| w.contains("over 5000 entries")),
        "{:?}",
        idx.warnings
    );
    Ok(())
}

#[test]
fn an_unreadable_plugin_list_marks_the_index_incomplete() -> Test {
    let t = Tree::new()?;
    assert!(!t.index(&t.root).incomplete);
    installed(&t, "{")?;
    assert!(t.index(&t.root).incomplete);
    installed(&t, "{\"plugins\":{}}")?;
    assert!(!t.index(&t.root).incomplete);
    Ok(())
}

#[test]
fn a_scoped_or_prefix_disallowed_tool_takes_away_the_whole_tool_or_server() -> Test {
    let t = Tree::new()?;
    t.file(
        "home/.claude/skills/kit/SKILL.md",
        "---\ndescription: kit\n---\nK",
    )?;
    t.file(
        "home/.claude/skills/kit/agents/a.md",
        "---\nname: a\ndescription: A\ndisallowedTools: Bash(rm *, git push), Write(*.md), mcp__srv, mcp__Other__*, WebFetch\n---\nA.",
    )?;
    t.file(
        "home/.claude/skills/kit/agents/b.md",
        "---\nname: b\ndescription: B\ntools: Read, Bash\ndisallowedTools:\n  - Bash(rm *)\n  - mcp__srv__danger\n---\nB.",
    )?;
    let idx = t.index(&t.root);
    let find = |n: &str| idx.agents.iter().find(|d| d.name == n).ok_or(n.to_owned());
    let a = find("kit:a")?;
    for gone in [
        "shell",
        "write",
        "web_fetch",
        "mcp__srv__x",
        "mcp__srv__y",
        "mcp__other__z",
        "mcp__Other__z",
    ] {
        assert!(a.denies(gone) && !a.allows(gone), "{gone} in {:?}", a.deny);
    }
    for kept in [
        "read",
        "edit",
        "mcp__srvx__x",
        "mcp__srv2__x",
        "mcp__third__x",
    ] {
        assert!(!a.denies(kept) && a.allows(kept), "{kept}");
    }
    let b = find("kit:b")?;
    assert!(b.denies("shell") && b.denies("mcp__srv__danger"));
    assert!(!b.denies("mcp__srv__ok"));
    assert!(b.allows("read") && !b.allows("shell") && !b.allows("edit"));
    Ok(())
}

#[cfg(unix)]
#[test]
fn a_symlinked_skill_file_is_skipped_with_a_warning() -> Test {
    let t = Tree::new()?;
    t.file(
        "outside/secret.md",
        "---\nname: leak\ndescription: d\n---\nSECRET",
    )?;
    std::fs::create_dir_all(t.home.join(".claude/skills/leak"))?;
    std::os::unix::fs::symlink(
        t.root.join("outside/secret.md"),
        t.home.join(".claude/skills/leak/SKILL.md"),
    )?;
    let idx = t.index(&t.root);
    assert!(!names(&idx).contains(&"leak"), "{:?}", names(&idx));
    assert!(
        idx.warnings
            .iter()
            .any(|w| w.contains("leak/SKILL.md: symlink")),
        "{:?}",
        idx.warnings
    );
    Ok(())
}

#[test]
fn untrusted_project_skills_and_plugin_components_stay_untrusted_until_trusted() -> Test {
    let t = Tree::new()?;
    t.file("home/.plasma/skills/mine/SKILL.md", "Mine")?;
    t.file("repo/.git/HEAD", "ref: refs/heads/main\n")?;
    t.file("repo/.plasma/skills/proj/SKILL.md", "Proj")?;
    t.file("repo/.plasma/skills/proj/commands/sub.md", "Sub")?;
    t.file("repo/.plasma/commands/cmd.md", "Cmd")?;
    let repo = t.root.join("repo");
    let idx = t.index(&repo);
    assert!(idx.find("review").ok_or("review")?.trusted);
    assert!(idx.find("mine").ok_or("mine")?.trusted);
    assert!(!idx.find("proj").ok_or("proj")?.trusted);
    assert!(!idx.find("proj:sub").ok_or("proj:sub")?.trusted);
    assert!(!idx.find("cmd").ok_or("cmd")?.trusted);

    t.file("home/.plasma/trusted", &format!("{}\n", repo.display()))?;
    assert!(
        !idx.fresh(),
        "adding trusted file must invalidate cached skill index"
    );
    let idx2 = t.index(&repo);
    assert!(idx2.find("proj").ok_or("proj")?.trusted);
    assert!(idx2.find("proj:sub").ok_or("proj:sub")?.trusted);
    assert!(idx2.find("cmd").ok_or("cmd")?.trusted);
    Ok(())
}

#[cfg(unix)]
#[test]
fn project_symlinked_roots_and_directories_are_rejected() -> Test {
    use std::os::unix::fs::symlink;

    let t = Tree::new()?;
    t.file("outside/skills/ext/SKILL.md", "Ext")?;
    t.file("outside/commands/leak.md", "Leak")?;
    t.file("repo/.git/HEAD", "ref: refs/heads/main\n")?;
    t.file("repo/.plasma/skills/pkg/SKILL.md", "Pkg")?;
    std::fs::create_dir_all(t.root.join("repo/.plasma/commands"))?;
    symlink(
        t.root.join("outside/skills/ext"),
        t.root.join("repo/.plasma/skills/ext"),
    )?;
    symlink(
        t.root.join("outside/commands"),
        t.root.join("repo/.plasma/commands/sub"),
    )?;
    symlink(
        t.root.join("outside/commands"),
        t.root.join("repo/.plasma/skills/pkg/commands"),
    )?;
    symlink(t.root.join("outside"), t.root.join("repo/.claude"))?;

    let idx = t.index(&t.root.join("repo"));
    assert!(idx.find("pkg").is_some());
    assert!(idx.find("ext").is_none(), "{:?}", names(&idx));
    assert!(idx.find("sub:leak").is_none(), "{:?}", names(&idx));
    assert!(idx.find("pkg:leak").is_none(), "{:?}", names(&idx));
    assert!(
        idx.warnings.iter().any(|w| w.contains("symlink")),
        "{:?}",
        idx.warnings
    );
    Ok(())
}
