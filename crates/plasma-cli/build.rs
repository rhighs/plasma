//! Derives `PLASMA_VERSION` from git (`X.Y.Z` on a matching `vX.Y.Z` tag, else
//! `X.Y.Z-dev.<rev-count>+<short-sha>`), falling back to `CARGO_PKG_VERSION`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let Ok(manifest) = std::env::var("CARGO_MANIFEST_DIR") else {
        return;
    };
    let Ok(pkg) = std::env::var("CARGO_PKG_VERSION") else {
        return;
    };
    let dir = Path::new(&manifest);
    println!("cargo:rerun-if-changed={}", dir.join("src").display());
    let Some(root) = git(dir, &["rev-parse", "--show-toplevel"])
        .and_then(|s| s.lines().next().map(PathBuf::from))
    else {
        println!("cargo:rustc-env=PLASMA_VERSION={pkg}");
        return;
    };
    for arg in ["--absolute-git-dir", "--git-common-dir"] {
        if let Some(d) = git(&root, &["rev-parse", arg]) {
            let p = PathBuf::from(d.trim());
            let git_dir = if p.is_absolute() { p } else { root.join(p) };
            for file in ["HEAD", "index", "packed-refs", "refs"] {
                let target = git_dir.join(file);
                if target.exists() {
                    println!("cargo:rerun-if-changed={}", target.display());
                }
            }
        }
    }
    let version = dev_version(&pkg, &root).unwrap_or(pkg);
    println!("cargo:rustc-env=PLASMA_VERSION={version}");
}

fn dev_version(pkg: &str, root: &Path) -> Option<String> {
    let tag = format!("v{pkg}");
    if git(root, &["tag", "--points-at", "HEAD"])?
        .lines()
        .any(|c| c == tag)
    {
        return Some(pkg.to_owned());
    }
    let count = git(root, &["rev-list", "--count", "HEAD"])?;
    let commit = git(root, &["rev-parse", "--short=10", "HEAD"])?;
    Some(format!("{pkg}-dev.{count}+{commit}"))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| {
            String::from_utf8(out.stdout)
                .ok()
                .map(|t| t.trim().to_owned())
        })
        .flatten()
}
