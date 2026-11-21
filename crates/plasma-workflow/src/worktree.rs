//! Git worktrees for `agent(prompt, { isolation: "worktree" })`: one fresh
//! worktree and branch per call, kept when the agent left changes or commits.
//! A branch with commits beyond its base is never deleted.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tokio::process::Command;
use tokio::sync::Mutex;

/// Serializes git calls that write the shared repository: parallel agents add and remove worktrees at once.
static LOCK: Mutex<()> = Mutex::const_new(());

/// A git worktree and branch made for one agent call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    /// The worktree root.
    pub path: PathBuf,
    /// The branch checked out in it.
    pub branch: String,
    /// Where the agent works: the worktree path plus the session directory's offset in its repository.
    pub dir: PathBuf,
}

impl Worktree {
    /// The `{ path, branch }` payload returned in the agent result.
    pub fn json(&self) -> Value {
        json!({ "path": self.path.display().to_string(), "branch": self.branch })
    }

    /// The line naming the worktree, appended to the agent prompt.
    pub fn note(&self) -> String {
        format!("Worktree: {} (branch {})", self.path.display(), self.branch)
    }
}

fn dir_of(root: &Path, run: &str, call: &str) -> PathBuf {
    root.join(run).join(call)
}

fn base_key(branch: &str) -> String {
    format!("branch.{branch}.plasmabase")
}

const NO_SIGN: [&str; 2] = ["-c", "commit.gpgsign=false"];
const IDENT: [&str; 4] = [
    "-c",
    "user.name=plasma",
    "-c",
    "user.email=plasma@localhost",
];

async fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    git_with(dir, &[], args).await
}

async fn git_with(dir: &Path, pre: &[&str], args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(pre)
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("cannot run git: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

/// The worktree of call `key` of `run` under `root`, on a new branch from the HEAD of the repository holding
/// `session_dir`. An existing worktree of the same call, left by an interrupted attempt, is reused, and so is a
/// branch left without its worktree, with its commits.
pub async fn create(
    root: &Path,
    session_dir: &Path,
    run: &str,
    key: &str,
) -> Result<Worktree, String> {
    let not_repo = |_| {
        format!(
            "agent() isolation \"worktree\" needs a git repository, and {} is not inside one",
            session_dir.display()
        )
    };
    let top = git(session_dir, &["rev-parse", "--show-toplevel"])
        .await
        .map_err(not_repo)?;
    let prefix = git(session_dir, &["rev-parse", "--show-prefix"]).await?;
    let call = key.replace(':', "-");
    let path = dir_of(root, run, &call);
    let wt = Worktree {
        dir: path.join(prefix),
        branch: format!("plasma-{run}-{call}"),
        path,
    };
    if !tokio::fs::try_exists(wt.path.join(".git"))
        .await
        .unwrap_or(false)
    {
        add(root, Path::new(&top), run, &wt).await?;
    }
    if !tokio::fs::metadata(&wt.dir).await.is_ok_and(|m| m.is_dir()) {
        let dir = wt.dir.strip_prefix(&wt.path).unwrap_or(&wt.dir);
        let _ = settle(&wt).await;
        return Err(format!(
            "agent() isolation \"worktree\": {} does not exist at HEAD of {top}, so the worktree has no such directory; commit it first",
            dir.display()
        ));
    }
    Ok(wt)
}

async fn add(root: &Path, top: &Path, run: &str, wt: &Worktree) -> Result<(), String> {
    let _guard = LOCK.lock().await;
    let head = git(top, &["rev-parse", "--verify", "HEAD"])
        .await
        .map_err(|_| {
            format!(
                "agent() isolation \"worktree\" needs a commit: {} has no HEAD yet",
                top.display()
            )
        })?;
    tokio::fs::create_dir_all(root.join(run))
        .await
        .map_err(|e| format!("cannot create the worktree directory: {e}"))?;
    git(top, &["worktree", "prune"]).await?;
    let path = wt.path.display().to_string();
    let heads = format!("refs/heads/{}", wt.branch);
    if git(top, &["rev-parse", "--verify", "--quiet", &heads])
        .await
        .is_ok()
    {
        git(top, &["worktree", "add", &path, &wt.branch]).await?;
    } else {
        git(top, &["worktree", "add", "-b", &wt.branch, &path, &head]).await?;
        git(top, &["config", &base_key(&wt.branch), &head]).await?;
    }
    Ok(())
}

/// Whether `settle` kept the worktree or retired it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    Kept,
    Retired,
}

/// Retires the worktree when the agent changed nothing and committed nothing.
pub async fn settle(wt: &Worktree) -> Result<Settled, String> {
    let status = git(&wt.path, &["status", "--porcelain"]).await?;
    let head = git(&wt.path, &["rev-parse", "HEAD"]).await?;
    let base = git(&wt.path, &["config", &base_key(&wt.branch)]).await?;
    if !status.is_empty() || head != base {
        return Ok(Settled::Kept);
    }
    retire(&wt.path, &wt.branch, "").await;
    Ok(Settled::Retired)
}

/// Retires every worktree `run` kept: uncommitted work is committed to its branch, the worktree directory is
/// removed, and the branch is deleted only when it holds nothing beyond its base.
pub async fn remove_run(root: &Path, run: &str) {
    let dir = root.join(run);
    let Ok(mut rd) = tokio::fs::read_dir(&dir).await else {
        return;
    };
    while let Ok(Some(e)) = rd.next_entry().await {
        let name = e.file_name().to_string_lossy().into_owned();
        retire(&e.path(), &format!("plasma-{run}-{name}"), &name).await;
    }
    let _ = tokio::fs::remove_dir(&dir).await;
}

async fn retire(path: &Path, branch: &str, call: &str) {
    let _guard = LOCK.lock().await;
    let repo = git(
        path,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )
    .await;
    let Ok(repo) = repo else {
        let _ = tokio::fs::remove_dir(path).await;
        return;
    };
    let Ok(status) = git(path, &["status", "--porcelain"]).await else {
        return;
    };
    if !status.is_empty() && !save(path, call).await {
        return;
    }
    let (Ok(head), base) = (
        git(path, &["rev-parse", "HEAD"]).await,
        git(path, &["config", &base_key(branch)]).await,
    ) else {
        return;
    };
    let repo = Path::new(&repo);
    let p = path.display().to_string();
    if git(repo, &["worktree", "remove", "--force", &p])
        .await
        .is_err()
    {
        return;
    }
    if base.is_ok_and(|b| b == head) {
        let _ = git(repo, &["branch", "-D", branch]).await;
    }
    let _ = tokio::fs::remove_dir_all(path).await;
    if let Some(run) = path.parent() {
        let _ = tokio::fs::remove_dir(run).await;
    }
}

/// Commits everything in the worktree, untracked files included; false when git refuses.
async fn save(path: &Path, call: &str) -> bool {
    let msg = format!("wip: plasma workflow agent {call}");
    if git_with(path, &NO_SIGN, &["add", "-A"]).await.is_err() {
        return false;
    }
    let commit = ["commit", "--no-verify", "-q", "-m", &msg];
    if git_with(path, &NO_SIGN, &commit).await.is_ok() {
        return true;
    }
    let pre = [NO_SIGN.as_slice(), IDENT.as_slice()].concat();
    git_with(path, &pre, &commit).await.is_ok()
}
