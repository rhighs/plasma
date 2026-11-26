use super::*;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, symlink};
use std::process::Command;
use tempfile::TempDir;

type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

struct Fixture {
    _temp: TempDir,
    root: PathBuf,
    state: PathBuf,
    checkout: PathBuf,
}

impl Fixture {
    fn new() -> std::result::Result<Self, Box<dyn std::error::Error>> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().canonicalize()?;
        let state = root.join("state");
        let checkout = root.join("checkout");
        fs::create_dir(&state)?;
        fs::create_dir(&checkout)?;
        Ok(Self {
            _temp: temp,
            root,
            state,
            checkout,
        })
    }

    fn store(&self) -> Result<LocalMemory> {
        LocalMemory::new(&self.state, &self.checkout)
    }

    fn scope_path(&self, store: &LocalMemory) -> PathBuf {
        self.state.join(MEMORY_DIR).join(&store.scope)
    }

    fn git(&self, path: &Path, args: &[&OsStr]) -> TestResult {
        let output = Command::new("git")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.root)
            .env("XDG_CONFIG_HOME", &self.root)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args(["-c", "core.hooksPath=/dev/null"])
            .current_dir(path)
            .args(args)
            .output()?;
        assert!(
            output.status.success(),
            "git fixture failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(())
    }
}

#[test]
fn canonical_alias_shares_scope_but_worktree_and_other_repo_do_not() -> TestResult {
    let f = Fixture::new()?;
    let linked = f.root.join("linked");
    let other = f.root.join("other");
    let alias = f.root.join("alias");
    fs::create_dir(&other)?;
    let init = [OsStr::new("init"), OsStr::new("--template=")];
    f.git(&f.checkout, &init)?;
    f.git(&other, &init)?;
    f.git(
        &f.checkout,
        &[
            OsStr::new("worktree"),
            OsStr::new("add"),
            OsStr::new("--orphan"),
            OsStr::new("-b"),
            OsStr::new("fixture"),
            linked.as_os_str(),
        ],
    )?;
    symlink(&f.checkout, &alias)?;
    f.store()?.remember("same", "# Main")?;
    assert!(LocalMemory::new(&f.state, &alias)?.read("same")?.as_deref() == Some("# Main"));
    for checkout in [&linked, &other] {
        let store = LocalMemory::new(&f.state, checkout)?;
        assert!(store.list()?.is_empty());
        assert!(store.read("same")?.is_none());
        store.remember("same", "# Separate")?;
    }
    assert!(f.store()?.read("same")?.as_deref() == Some("# Main"));
    Ok(())
}

#[test]
fn reopens_and_forgets_without_creating_on_read() -> TestResult {
    let f = Fixture::new()?;
    let store = f.store()?;
    assert!(store.list()?.is_empty());
    assert!(store.read("gone")?.is_none());
    assert!(!store.forget("gone")?);
    assert!(!f.state.join(MEMORY_DIR).exists());
    store.remember("later", "# Later\n")?;
    store.remember("earlier", "# Earlier\n")?;
    drop(store);

    let store = f.store()?;
    assert_eq!(store.list()?, ["earlier", "later"]);
    assert!(store.read("later")?.as_deref() == Some("# Later\n"));
    assert!(store.forget("later")?);
    assert!(!store.forget("later")?);
    assert!(f.store()?.read("later")?.is_none());
    assert_eq!(f.store()?.list()?, ["earlier"]);
    Ok(())
}

#[test]
fn bounds_note_bodies_and_directory_scan() -> TestResult {
    let f = Fixture::new()?;
    let store = f.store()?;
    assert!(matches!(
        store.remember("../escape", ""),
        Err(Error::InvalidId)
    ));
    let exact = "x".repeat(MAX_NOTE_BYTES);
    store.remember("note", &exact)?;
    assert!(
        store
            .read("note")?
            .is_some_and(|text| text.len() == MAX_NOTE_BYTES)
    );
    let oversized = "x".repeat(MAX_NOTE_BYTES + 1);
    assert!(matches!(
        store.remember("note", &oversized),
        Err(Error::NoteTooLarge)
    ));
    assert!(store.read("note")?.as_deref() == Some(exact.as_str()));
    let note = f.scope_path(&store).join("note.md");
    fs::write(&note, oversized)?;
    assert_eq!(store.list()?, ["note"]);
    assert!(matches!(store.read("note"), Err(Error::NoteTooLarge)));
    fs::write(note, [0xff])?;
    assert!(matches!(store.read("note"), Err(Error::InvalidText)));

    for i in 1..MAX_NOTES {
        store.remember(&format!("n-{i}"), "")?;
    }
    assert_eq!(store.list()?.len(), MAX_NOTES);
    assert!(matches!(
        store.remember("overflow", ""),
        Err(Error::TooManyEntries)
    ));
    store.remember("note", "# Replaced")?;
    fs::write(f.scope_path(&store).join("unrecognized"), [])?;
    assert!(matches!(store.list(), Err(Error::TooManyEntries)));
    assert!(store.forget("note")?);
    assert_eq!(store.list()?.len(), MAX_NOTES - 1);
    Ok(())
}

#[test]
fn interrupted_write_is_invisible_and_the_next_writer_replaces_it() -> TestResult {
    let f = Fixture::new()?;
    let store = f.store()?;
    store.remember("note", "# Before")?;
    let writer = store.scope_dir(false)?.ok_or("missing scope")?;
    lock_writer(&writer)?;
    // Stop at the production staging boundary, before rename.
    stage(&writer, "# Interrupted")?;
    assert!(matches!(
        store.remember("note", "# Competing"),
        Err(Error::Busy)
    ));
    assert!(matches!(store.forget("note"), Err(Error::Busy)));
    drop(writer);
    drop(store);

    let reopened = f.store()?;
    assert!(reopened.read("note")?.as_deref() == Some("# Before"));
    assert_eq!(reopened.list()?, ["note"]);
    reopened.remember("note", "# After")?;
    assert!(reopened.read("note")?.as_deref() == Some("# After"));
    assert!(!f.scope_path(&reopened).join(PENDING).exists());
    Ok(())
}

#[test]
fn rejects_links_at_store_boundaries() -> TestResult {
    let f = Fixture::new()?;
    let outside = f.root.join("outside");
    fs::create_dir(&outside)?;
    let alias = f.root.join("state-link");
    symlink(&f.state, &alias)?;
    assert!(
        LocalMemory::new(&alias, &f.checkout)?
            .remember("note", "")
            .is_err()
    );
    let store = f.store()?;
    let memory = f.state.join(MEMORY_DIR);
    symlink(&outside, &memory)?;
    assert!(store.list().is_err());
    assert!(store.remember("note", "").is_err());
    assert!(fs::read_dir(&outside)?.next().is_none());
    fs::remove_file(&memory)?;
    store.remember("note", "")?;
    let scope = f.scope_path(&store);
    let moved = f.root.join("moved");
    fs::rename(&scope, &moved)?;
    symlink(&moved, &scope)?;
    assert!(store.read("note").is_err());
    assert!(store.forget("note").is_err());
    fs::remove_file(&scope)?;
    fs::rename(moved, &scope)?;
    fs::remove_file(scope.join("note.md"))?;
    let external = outside.join("target");
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&external)?
        .write_all(b"outside")?;
    let note = scope.join("note.md");
    symlink(&external, &note)?;
    assert!(matches!(store.read("note"), Err(Error::UnsafeEntry)));
    assert!(matches!(
        store.remember("note", ""),
        Err(Error::UnsafeEntry)
    ));
    assert!(matches!(store.forget("note"), Err(Error::UnsafeEntry)));
    fs::remove_file(&note)?;
    fs::hard_link(&external, &note)?;
    assert!(matches!(store.read("note"), Err(Error::UnsafeEntry)));
    fs::remove_file(&note)?;
    symlink(&external, scope.join(PENDING))?;
    store.remember("note", "# Local")?;
    assert!(fs::read(external)? == b"outside");
    assert_eq!(fs::metadata(scope)?.permissions().mode() & 0o777, 0o700);
    assert_eq!(fs::metadata(note)?.permissions().mode() & 0o777, 0o600);
    Ok(())
}
