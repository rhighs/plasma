//! The version a build reports, derived from the git state at build time.
//!
//! A tagged `HEAD` (a `vX.Y.Z` tag pointing at it) releases as `X.Y.Z`.
//! Anything else is a development build, `X.Y.Z-dev.<rev-list-count>+<short
//! sha>`, so every commit increments the version without a manual bump. The
//! count and sha come from the repository, so two checkouts of the same
//! commit report the same version and no two different commits can collide.
//!
//! Builds outside a git repository (a crates.io export, a source tarball)
//! fall back to the package version.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The derived version and, when a repository was found, its root.
pub struct Info {
    pub version: String,
    pub root: Option<PathBuf>,
}

/// Derive the version for a build of `pkg_version` from the repository
/// around `dir` (a build script's working directory is the package root).
pub fn derive(dir: &Path, pkg_version: &str) -> Info {
    let Some(root) = repository(dir) else {
        return Info {
            version: pkg_version.to_owned(),
            root: None,
        };
    };
    let version = dev_version(pkg_version, &root).unwrap_or_else(|| pkg_version.to_owned());
    Info {
        version,
        root: Some(root),
    }
}

/// The build-script entry point: derives the version for this package and
/// emits it as `PLASMA_VERSION`, plus the rerun hints that keep it tracking
/// the repository (the package sources and the git refs).
pub fn build() {
    let manifest = match std::env::var("CARGO_MANIFEST_DIR") {
        Ok(dir) => dir,
        Err(_) => return,
    };
    let pkg_version = match std::env::var("CARGO_PKG_VERSION") {
        Ok(version) => version,
        Err(_) => return,
    };
    let info = derive(std::path::Path::new(&manifest), &pkg_version);
    println!("cargo:rustc-env=PLASMA_VERSION={}", info.version);
    println!("cargo:rerun-if-changed={}", src_dir(&manifest));
    if let Some(root) = info.root {
        for dir in git_dirs(&root) {
            for file in ["HEAD", "index", "packed-refs", "refs"] {
                let path = dir.join(file);
                if path.exists() {
                    println!("cargo:rerun-if-changed={}", path.display());
                }
            }
        }
    }
}

/// The per-worktree git dir first, then the shared one (a linked worktree's
/// `.git` is a file pointing elsewhere).
fn git_dirs(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for arg in ["--absolute-git-dir", "--git-common-dir"] {
        let Some(dir) = git(root, &["rev-parse", arg]) else {
            continue;
        };
        let dir = PathBuf::from(dir.trim());
        let dir = if dir.is_absolute() {
            dir
        } else {
            root.join(dir)
        };
        if !out.contains(&dir) {
            out.push(dir);
        }
    }
    out
}

fn src_dir(manifest: &str) -> String {
    std::path::Path::new(manifest)
        .join("src")
        .display()
        .to_string()
}

fn repository(dir: &Path) -> Option<PathBuf> {
    let out = git(dir, &["rev-parse", "--show-toplevel"])?;
    let line = out.lines().next()?;
    Some(PathBuf::from(line))
}

fn dev_version(pkg_version: &str, root: &Path) -> Option<String> {
    let tag = format!("v{pkg_version}");
    let tagged = git(root, &["tag", "--points-at", "HEAD"])?
        .lines()
        .any(|candidate| candidate == tag);
    if tagged {
        return Some(pkg_version.to_owned());
    }
    let count = git(root, &["rev-list", "--count", "HEAD"])?;
    let commit = git(root, &["rev-parse", "--short=10", "HEAD"])?;
    Some(format!("{pkg_version}-dev.{count}+{commit}"))
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    String::from_utf8(out.stdout)
        .ok()
        .map(|text| text.trim().to_owned())
}
