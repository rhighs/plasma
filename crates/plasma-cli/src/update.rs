//! `plasma update`: installs the latest development commit.
//!
//! Development builds ship from the repository itself: the command keeps a
//! checkout under the data dir, syncs it to `origin/main`, runs the repo's
//! `install.sh` (which builds and swaps the binaries in place), and stops a
//! managed server so its service restarts it on the new build. Releases are
//! the same flow with a tagged commit; nothing about the install differs.

use std::path::Path;
use std::process::Command;

pub const USAGE: &str = "usage: plasma update";

const REPO: &str = "https://github.com/superaligned-to/plasma";

pub async fn main(args: &[String]) -> Result<u8, String> {
    match args {
        [] => {}
        _ => return Err(USAGE.to_owned()),
    }
    let data = plasma_store::default_dir().ok_or("set HOME or XDG_DATA_HOME")?;
    let dir = data.join("repo");
    let head = sync(&dir, REPO)?;
    println!(
        "plasma: dev checkout at {} ({head}); building and installing",
        dir.display()
    );
    build_and_install(&dir)?;
    restart().await?;
    Ok(0)
}

/// Clone `origin` into `dir`, or update the checkout there to the head of
/// its `main`. Returns the short sha now checked out.
fn sync(dir: &Path, origin: &str) -> Result<String, String> {
    if dir.join(".git").exists() {
        git(dir, &["fetch", "origin"])?;
        git(dir, &["reset", "--hard", "origin/main"])?;
    } else {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        git(
            dir.parent().unwrap_or(dir),
            &["clone", origin, &dir.to_string_lossy()],
        )?;
    }
    git(dir, &["rev-parse", "--short=10", "HEAD"])
}

fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|e| format!("git {}: {e}", args.join(" ")))?;
    if !out.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

fn build_and_install(dir: &Path) -> Result<(), String> {
    let (script, mut cmd) = if cfg!(windows) {
        let script = dir.join("install.ps1");
        let mut cmd = Command::new("powershell");
        cmd.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"])
            .arg(&script);
        (script, cmd)
    } else {
        let script = dir.join("install.sh");
        (script.clone(), Command::new(script))
    };
    let status = cmd
        .status()
        .map_err(|e| format!("{}: {e}", script.display()))?;
    if !status.success() {
        return Err(format!("{} failed", script.display()));
    }
    Ok(())
}

/// A managed server keeps running the old binary until it restarts; stop it
/// so its service brings it back on the new build. Without a service, the
/// next `plasma` start picks the new build up anyway.
async fn restart() -> Result<(), String> {
    let managed = crate::service::active_for_store().is_some();
    let l = crate::load()?;
    crate::daemon::stop(&l, crate::daemon::Stop::Graceful).await?;
    if managed {
        println!("plasma: the service is restarting the server on the new build");
    } else {
        println!("plasma: the next `plasma` starts a server on the new build");
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn git(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    }

    /// An origin repo with one commit on `main`, carrying `f`.
    fn origin() -> (tempfile::TempDir, String) {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        std::fs::write(dir.path().join("f"), "one").unwrap();
        git(dir.path(), &["add", "f"]);
        git(
            dir.path(),
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "chore: one",
            ],
        );
        let head = git(dir.path(), &["rev-parse", "--short=10", "HEAD"]);
        (dir, head)
    }

    #[test]
    fn sync_clones_a_missing_checkout() {
        let (src, head) = origin();
        let dst = tempfile::tempdir().unwrap();
        let repo_path = dst.path().join("repo");
        let got = sync(&repo_path, src.path().to_str().unwrap()).unwrap();
        assert_eq!(got, head);
        assert_eq!(std::fs::read_to_string(repo_path.join("f")).unwrap(), "one");
    }

    #[test]
    fn sync_moves_an_existing_checkout_to_the_origin_head() {
        let (src, _) = origin();
        let dst = tempfile::tempdir().unwrap();
        let repo = dst.path().join("repo");
        sync(&repo, src.path().to_str().unwrap()).unwrap();
        std::fs::write(src.path().join("f"), "two").unwrap();
        git(src.path(), &["add", "f"]);
        git(
            src.path(),
            &[
                "-c",
                "user.email=t@t",
                "-c",
                "user.name=t",
                "commit",
                "-qm",
                "chore: two",
            ],
        );
        let head = git(src.path(), &["rev-parse", "--short=10", "HEAD"]);
        assert_eq!(sync(&repo, src.path().to_str().unwrap()).unwrap(), head);
        assert_eq!(std::fs::read_to_string(repo.join("f")).unwrap(), "two");
    }

    #[test]
    fn sync_reports_a_bad_origin() {
        let dst = tempfile::tempdir().unwrap();
        let err = sync(
            &dst.path().join("repo"),
            dst.path().join("nope").to_str().unwrap(),
        );
        assert!(err.is_err());
    }
}
