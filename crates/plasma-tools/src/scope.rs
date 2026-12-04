use std::path::{Path, PathBuf};

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty() && cfg!(windows)))
        .map(PathBuf::from)
}

pub fn walk_allows(
    root: &Path,
    home: Option<&Path>,
) -> impl Fn(&Path) -> bool + Send + Sync + 'static {
    let real = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
    let real_root = real(root);
    let lib = home.map(|h| real(h).join("Library")).and_then(|l| {
        Some(
            root.join(
                l.strip_prefix(&real_root)
                    .ok()
                    .filter(|r| !r.as_os_str().is_empty())?,
            ),
        )
    });
    move |p| lib.as_deref() != Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prunes_library_from_home_and_ancestors_only() -> std::io::Result<()> {
        let tmp = tempfile::tempdir()?;
        let home = &tmp.path().join("u").join("me");
        let lib = home.join("Library");
        std::fs::create_dir_all(&lib)?;
        let skips = |root: &Path| !walk_allows(root, Some(home))(&lib);
        assert!(skips(home));
        assert!(skips(&tmp.path().join("u")));
        assert!(skips(tmp.path()));
        assert!(!skips(&lib));
        assert!(!skips(&lib.join("Containers")));
        assert!(!skips(&home.join("src")));
        assert!(walk_allows(home, None)(&lib));
        Ok(())
    }

    #[test]
    fn a_missing_home_or_root_never_fails() {
        let gone = Path::new("/nonexistent-plasma-home");
        assert!(!walk_allows(gone, Some(gone))(&gone.join("Library")));
        assert!(walk_allows(
            Path::new("/nonexistent-plasma-root"),
            Some(gone)
        )(&gone.join("Library")));
    }
}
