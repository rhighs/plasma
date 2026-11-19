use std::process::Command;

type Test<T = ()> = Result<T, Box<dyn std::error::Error>>;

#[test]
fn development_version_tracks_the_commit() -> Test {
    let out = Command::new(env!("CARGO_BIN_EXE_plasma"))
        .arg("--version")
        .output()?;
    assert!(out.status.success());
    let got = String::from_utf8(out.stdout)?.trim().to_owned();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let git = |args: &[&str]| -> Test<String> {
        let out = Command::new("git").args(args).current_dir(&root).output()?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned().into());
        }
        Ok(String::from_utf8(out.stdout)?.trim().to_owned())
    };
    let version = env!("CARGO_PKG_VERSION");
    let tag = format!("v{version}");
    let tagged = git(&["tag", "--points-at", "HEAD"])?
        .lines()
        .any(|candidate| candidate == tag);
    let want = if tagged {
        format!("plasma {version}")
    } else {
        let count = git(&["rev-list", "--count", "HEAD"])?;
        let commit = git(&["rev-parse", "--short=10", "HEAD"])?;
        format!("plasma {version}-dev.{count}+{commit}")
    };
    assert_eq!(got, want);
    Ok(())
}
