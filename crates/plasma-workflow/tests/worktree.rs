use std::path::Path;
use std::process::Command;

use plasma_workflow::worktree::{Settled, create, remove_run, settle};

type Test = Result<(), Box<dyn std::error::Error>>;

fn git(dir: &Path, args: &[&str]) -> Result<String, Box<dyn std::error::Error>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .output()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn repo(dir: &Path) -> Test {
    git(dir, &["init", "-q"])?;
    std::fs::write(dir.join("f.txt"), "base\n")?;
    git(dir, &["add", "."])?;
    git(dir, &["commit", "-q", "-m", "base"])?;
    Ok(())
}

#[tokio::test]
async fn an_interrupted_call_reuses_its_worktree() -> Test {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    repo(&work)?;
    let root = tmp.path().join("data/worktrees");
    let first = create(&root, &work, "wfr_1", "abc:0").await?;
    std::fs::write(first.path.join("half.txt"), "partial")?;
    let again = create(&root, &work, "wfr_1", "abc:0").await?;
    assert_eq!(first, again);
    assert!(again.path.join("half.txt").exists());
    assert_eq!(git(&work, &["worktree", "list"])?.lines().count(), 2);
    assert_eq!(settle(&again).await?, Settled::Kept);
    assert!(again.path.exists());
    remove_run(&root, "wfr_1").await;
    assert!(!root.join("wfr_1").exists());
    let kept = git(&work, &["show", &format!("{}:half.txt", again.branch)])?;
    assert_eq!(kept, "partial");
    Ok(())
}

#[tokio::test]
async fn a_commit_alone_keeps_the_worktree() -> Test {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    repo(&work)?;
    let root = tmp.path().join("wt");
    let wt = create(&root, &work, "wfr_2", "k:0").await?;
    std::fs::write(wt.path.join("g.txt"), "g")?;
    git(&wt.path, &["add", "."])?;
    git(&wt.path, &["commit", "-q", "-m", "g"])?;
    assert_eq!(settle(&wt).await?, Settled::Kept);
    Ok(())
}

#[tokio::test]
async fn a_subdirectory_session_works_in_the_same_subdirectory_of_the_worktree() -> Test {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(work.join("sub"))?;
    std::fs::write(work.join("sub/x.txt"), "x")?;
    repo(&work)?;
    let root = tmp.path().join("wt");
    let wt = create(&root, &work.join("sub"), "wfr_3", "k:0").await?;
    assert_eq!(wt.dir, wt.path.join("sub"));
    assert!(wt.dir.join("x.txt").exists());
    assert_eq!(settle(&wt).await?, Settled::Retired);
    assert!(!wt.path.exists());
    Ok(())
}

#[tokio::test]
async fn outside_a_repository_create_fails() -> Test {
    let tmp = tempfile::tempdir()?;
    let err = create(&tmp.path().join("wt"), tmp.path(), "wfr_4", "k:0")
        .await
        .err()
        .ok_or("created")?;
    assert!(err.contains("needs a git repository"), "{err}");
    Ok(())
}

#[tokio::test]
async fn a_branch_left_without_its_worktree_is_reused_with_its_commits() -> Test {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    repo(&work)?;
    let root = tmp.path().join("wt");
    let wt = create(&root, &work, "wfr_5", "k:0").await?;
    std::fs::write(wt.path.join("kept.txt"), "kept")?;
    git(&wt.path, &["add", "."])?;
    git(&wt.path, &["commit", "-q", "-m", "kept"])?;
    std::fs::remove_dir_all(&wt.path)?;
    let again = create(&root, &work, "wfr_5", "k:0").await?;
    assert_eq!(again, wt);
    assert_eq!(std::fs::read_to_string(wt.path.join("kept.txt"))?, "kept");
    assert_eq!(settle(&again).await?, Settled::Kept);
    Ok(())
}

#[tokio::test]
async fn a_session_directory_missing_at_head_fails_naming_it_and_leaves_nothing() -> Test {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    repo(&work)?;
    std::fs::create_dir_all(work.join("fresh"))?;
    std::fs::write(work.join("fresh/u.txt"), "untracked")?;
    let root = tmp.path().join("wt");
    let err = create(&root, &work.join("fresh"), "wfr_6", "k:0")
        .await
        .err()
        .ok_or("created")?;
    assert!(err.contains("fresh"), "{err}");
    assert_eq!(git(&work, &["branch", "--list", "plasma-*"])?, "");
    assert_eq!(git(&work, &["worktree", "list"])?.lines().count(), 1);
    Ok(())
}

#[tokio::test]
async fn removing_a_run_saves_work_and_keeps_every_branch_that_holds_some() -> Test {
    let tmp = tempfile::tempdir()?;
    let work = tmp.path().join("work");
    std::fs::create_dir_all(&work)?;
    repo(&work)?;
    let root = tmp.path().join("wt");
    let dirty = create(&root, &work, "wfr_7", "a:0").await?;
    std::fs::write(dirty.path.join("f.txt"), "edited\n")?;
    std::fs::write(dirty.path.join("new.txt"), "untracked\n")?;
    let committed = create(&root, &work, "wfr_7", "b:0").await?;
    std::fs::write(committed.path.join("c.txt"), "c")?;
    git(&committed.path, &["add", "."])?;
    git(&committed.path, &["commit", "-q", "-m", "mine"])?;
    let clean = create(&root, &work, "wfr_7", "c:0").await?;
    remove_run(&root, "wfr_7").await;
    assert!(!root.join("wfr_7").exists());
    assert_eq!(git(&work, &["worktree", "list"])?.lines().count(), 1);
    let branches = git(
        &work,
        &["branch", "--list", "--format=%(refname:short)", "plasma-*"],
    )?;
    assert_eq!(
        branches.lines().collect::<Vec<_>>(),
        [dirty.branch.as_str(), committed.branch.as_str()]
    );
    assert!(!branches.contains(&clean.branch));
    let subject = |b: &str| git(&work, &["log", "-1", "--format=%s", b]);
    assert_eq!(subject(&dirty.branch)?, "wip: plasma workflow agent a-0");
    assert_eq!(subject(&committed.branch)?, "mine");
    let show = |b: &str, f: &str| git(&work, &["show", &format!("{b}:{f}")]);
    assert_eq!(show(&dirty.branch, "new.txt")?, "untracked");
    assert_eq!(show(&dirty.branch, "f.txt")?, "edited");
    Ok(())
}
