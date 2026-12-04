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
    let Some(root) = git(dir, &["rev-parse", "--show-toplevel"])
        .and_then(|s| s.lines().next().map(PathBuf::from))
    else {
        println!("cargo:rustc-env=PLASMA_VERSION={pkg}");
        return;
    };
    let git_dir = git(&root, &["rev-parse", "--absolute-git-dir"]).map(PathBuf::from);
    let common_dir = git(&root, &["rev-parse", "--git-common-dir"]).map(|path| {
        let path = PathBuf::from(path);
        if path.is_absolute() {
            path
        } else {
            root.join(path)
        }
    });
    let mut watch = Vec::new();
    if let Some(git_dir) = git_dir {
        watch.push(git_dir.join("HEAD"));
    }
    if let Some(common_dir) = common_dir {
        watch.push(common_dir.join("packed-refs"));
        watch.push(common_dir.join("refs"));
        watch.push(common_dir.join("refs/tags"));
    }
    watch.sort();
    watch.dedup();
    for path in watch {
        println!("cargo:rerun-if-changed={}", path.display());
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
