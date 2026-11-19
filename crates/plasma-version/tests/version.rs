#![allow(clippy::unwrap_used)]

use std::path::Path;
use std::process::Command;

use plasma_version::derive;

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q"]);
    git(
        dir.path(),
        &[
            "-c",
            "user.email=t@t",
            "-c",
            "user.name=t",
            "commit",
            "--allow-empty",
            "-qm",
            "chore: init",
        ],
    );
    dir
}

#[test]
fn development_build_tracks_the_commit() {
    let dir = repo();
    let sha = {
        let out = Command::new("git")
            .args(["rev-parse", "--short=10", "HEAD"])
            .current_dir(dir.path())
            .output()
            .unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_owned()
    };
    let info = derive(dir.path(), "0.2.0");
    assert_eq!(info.version, format!("0.2.0-dev.1+{sha}"));
    assert_eq!(info.root, Some(dir.path().canonicalize().unwrap()));
}

#[test]
fn tagged_head_releases_the_plain_version() {
    let dir = repo();
    git(dir.path(), &["tag", "v0.2.0"]);
    let info = derive(dir.path(), "0.2.0");
    assert_eq!(info.version, "0.2.0");
}

#[test]
fn outside_a_repository_the_package_version_stands() {
    let info = derive(Path::new("/"), "0.2.0");
    assert_eq!(info.version, "0.2.0");
    assert_eq!(info.root, None);
}
