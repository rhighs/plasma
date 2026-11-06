//! Read-only Git views for the operator. The model reaches Git through the
//! shell tool, so these are not in `all()`.

use std::path::Path;

use tokio::process::Command;

use crate::Error;

const CAP: usize = 256 * 1024;

pub async fn status(root: &Path) -> Result<String, Error> {
    git(root, &["status", "--porcelain=v1", "--branch"]).await
}

pub async fn diff(root: &Path, path: Option<&str>) -> Result<String, Error> {
    let mut args = vec!["diff", "--no-color", "--no-ext-diff", "HEAD"];
    if let Some(p) = path {
        args.extend(["--", p]);
    }
    git(root, &args).await
}

async fn git(root: &Path, args: &[&str]) -> Result<String, Error> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|err| Error::Failed(format!("cannot run git: {err}")))?;
    if !out.status.success() {
        return Err(Error::Failed(
            String::from_utf8_lossy(&out.stderr).trim().to_string(),
        ));
    }
    let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
    if text.len() > CAP {
        let mut cut = CAP;
        while !text.is_char_boundary(cut) {
            cut -= 1;
        }
        text.truncate(cut);
        text.push_str("\n(truncated)");
    }
    Ok(text)
}
