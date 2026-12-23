use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plasma_tools::{Ask, Change, Ctx, Error, Reply, Request, all, restore, run};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
type Log = Arc<Mutex<Vec<Request>>>;

fn ctx(root: &Path, ask: Ask) -> Ctx {
    Ctx {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        cancel: CancellationToken::new(),
        ask,
        out: None,
        read: None,
        confine_writes: false,
        web: Arc::default(),
    }
}

fn answer(reply: Reply) -> (Ask, Log) {
    let log: Log = Arc::default();
    let seen = Arc::clone(&log);
    let ask: Ask = Arc::new(move |req| {
        if let Ok(mut log) = seen.lock() {
            log.push(req);
        }
        let reply = reply.clone();
        Box::pin(async move { reply })
    });
    (ask, log)
}

fn asked(log: &Log) -> Vec<Request> {
    log.lock().map(|l| l.clone()).unwrap_or_default()
}

async fn fail(c: &Ctx, tool: &str, args: Value) -> String {
    run(tool, args, c)
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default()
}

#[tokio::test]
async fn edits_and_writes_restore_and_binary_is_refused() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n")?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    let edit = run(
        "edit",
        json!({ "path": "a.txt", "old": "two", "new": "2" }),
        &c,
    )
    .await?;
    let change = edit.change.ok_or("edit returns a change")?;
    assert!(change.patch().contains("-two\n+2\n"), "{}", change.patch());
    restore(&change).await?;
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt"))?,
        "one\ntwo\nthree\n"
    );

    let out = run(
        "write",
        json!({ "path": "new/b.txt", "content": "x\n" }),
        &c,
    )
    .await?;
    let change = out.change.ok_or("write returns a change")?;
    assert_eq!(change.before, None);
    restore(&change).await?;
    assert!(!dir.path().join("new/b.txt").exists());

    std::fs::write(dir.path().join("bin"), [0u8, 1, 2])?;
    assert!(
        fail(&c, "read", json!({ "path": "bin" }))
            .await
            .contains("binary")
    );
    Ok(())
}

#[tokio::test]
async fn write_over_non_utf8_records_bytes_and_read_rejects_zero_limit() -> R {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("latin1.txt");
    let orig = b"hello \xe9\n".to_vec();
    std::fs::write(&path, &orig)?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    let out = run(
        "write",
        json!({ "path": "latin1.txt", "content": "coffee\n" }),
        &c,
    )
    .await?;
    let change = out.change.ok_or("write returns a change")?;
    assert_eq!(change.before.as_deref(), Some(orig.as_slice()));
    let patch = change.patch();
    assert!(patch.contains("\n-hello "), "{patch}");
    assert!(patch.contains("\n+coffee\n"), "{patch}");
    restore(&change).await?;
    assert_eq!(std::fs::read(&path)?, orig);

    std::fs::write(dir.path().join("a.txt"), "one\ntwo\n")?;
    assert!(matches!(
        run("read", json!({ "path": "a.txt", "limit": 0 }), &c).await,
        Err(Error::Args(msg)) if msg == "limit must be at least 1"
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn atomic_writes_preserve_modes_symlinks_and_read_first() -> R {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("target");
    std::fs::write(&path, "one")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751))?;
    symlink("target", dir.path().join("link"))?;
    let mut c = ctx(dir.path(), answer(Reply::Cancel).0);
    c.read = Some(Default::default());
    for (tool, args) in [
        ("write", json!({ "path": "link", "content": "two" })),
        (
            "edit",
            json!({ "path": "link", "old": "one", "new": "two" }),
        ),
    ] {
        assert!(fail(&c, tool, args).await.contains("has not been read"));
    }
    assert_eq!(std::fs::read_to_string(&path)?, "one");
    let (resolved, _) = run("read", json!({ "path": "link" }), &c)
        .await?
        .file
        .ok_or("read returns a file")?;
    c.read = Some([resolved.clone()].into());
    for (tool, args, before, after) in [
        (
            "write",
            json!({ "path": "link", "content": "two" }),
            "one",
            "two",
        ),
        (
            "edit",
            json!({ "path": "link", "old": "two", "new": "three" }),
            "two",
            "three",
        ),
    ] {
        let out = run(tool, args, &c).await?;
        let change = out.change.ok_or("overwrite returns a change")?;
        assert_eq!(change.path, resolved);
        assert_eq!(change.before.as_deref(), Some(before.as_bytes()));
        assert_eq!(change.after, after);
        assert_eq!(out.file.ok_or("overwrite returns a file")?.0, resolved);
        assert_eq!(std::fs::read_to_string(&path)?, after);
        assert_eq!(
            std::fs::metadata(&path)?.permissions().mode() & 0o7777,
            0o751
        );
        assert_eq!(
            std::fs::read_link(dir.path().join("link"))?,
            Path::new("target")
        );
    }
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o551))?;
    for (tool, args) in [
        ("write", json!({ "path": "link", "content": "four" })),
        (
            "edit",
            json!({ "path": "link", "old": "three", "new": "four" }),
        ),
    ] {
        assert!(matches!(run(tool, args, &c).await, Err(Error::Failed(_))));
        assert_eq!(std::fs::read_to_string(&path)?, "three");
        assert_eq!(
            std::fs::metadata(&path)?.permissions().mode() & 0o7777,
            0o551
        );
    }
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 2);

    symlink("new/file", dir.path().join("dangling"))?;
    let out = run("write", json!({ "path": "dangling", "content": "new" }), &c).await?;
    assert_eq!(out.change.ok_or("write returns a change")?.before, None);
    assert_eq!(std::fs::read_to_string(dir.path().join("new/file"))?, "new");
    assert_eq!(
        std::fs::read_link(dir.path().join("dangling"))?,
        Path::new("new/file")
    );
    std::fs::write(dir.path().join("normal"), "normal")?;
    assert_eq!(
        std::fs::metadata(dir.path().join("new/file"))?
            .permissions()
            .mode(),
        std::fs::metadata(dir.path().join("normal"))?
            .permissions()
            .mode()
    );
    assert_eq!(std::fs::read_dir(dir.path().join("new"))?.count(), 1);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn an_overwrite_replaces_the_file_so_other_hard_links_keep_the_old_content() -> R {
    use std::os::unix::fs::MetadataExt;

    let dir = tempfile::tempdir()?;
    let (path, alias) = (dir.path().join("target"), dir.path().join("alias"));
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    for (tool, args, after) in [
        (
            "write",
            json!({ "path": "target", "content": "two" }),
            "two",
        ),
        (
            "edit",
            json!({ "path": "target", "old": "one", "new": "three" }),
            "three",
        ),
    ] {
        std::fs::write(&path, "one")?;
        std::fs::remove_file(&alias).ok();
        std::fs::hard_link(&path, &alias)?;
        let linked = std::fs::metadata(&path)?;
        assert_eq!(linked.nlink(), 2);
        run(tool, args, &c).await?;
        assert_eq!(std::fs::read_to_string(&path)?, after, "{tool}");
        assert_eq!(std::fs::read_to_string(&alias)?, "one", "{tool}");
        let (written, kept) = (std::fs::metadata(&path)?, std::fs::metadata(&alias)?);
        assert_ne!(written.ino(), kept.ino(), "{tool}");
        assert_eq!((written.nlink(), kept.nlink()), (1, 1), "{tool}");
    }
    Ok(())
}

#[tokio::test]
async fn edit_rejects_ambiguous_and_missing_matches() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("x.txt"), "x x x")?;
    std::fs::write(dir.path().join("b.rs"), "}\n}\n}")?;
    std::fs::write(
        dir.path().join("a.rs"),
        "fn main() {\n    let total = compute(1, 2);\n    println!(\"{total}\");\n}\n",
    )?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    run(
        "edit",
        json!({ "path": "x.txt", "old": "x", "new": "y", "all": true }),
        &c,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(dir.path().join("x.txt"))?, "y y y");
    let err = fail(
        &c,
        "edit",
        json!({ "path": "b.rs", "old": "}\n}", "new": "}" }),
    )
    .await;
    assert!(err.contains("matches 2 places"), "overlapping: {err}");

    let err = fail(
        &c,
        "edit",
        json!({ "path": "a.rs", "old": "    let total = compute(1, 3);", "new": "    let total = 7;" }),
    )
    .await;
    assert!(
        err.contains("old text not found in a.rs; closest lines:\n")
            && err.contains("2\t    let total = compute(1, 2);"),
        "{err}"
    );
    Ok(())
}

#[tokio::test]
async fn questions_unknown_tools_and_bad_arguments_are_typed() -> R {
    let dir = tempfile::tempdir()?;
    let args = json!({ "questions": [{ "question": "Which?", "options": ["a", "b"] }] });
    let (ask, log) = answer(Reply::Cancel);
    let c = ctx(dir.path(), ask);
    assert!(matches!(
        run("question", args.clone(), &c).await,
        Err(Error::Cancelled)
    ));
    assert_eq!(asked(&log), vec![Request::Question(args)]);
    for (tool, args) in [
        ("question", json!({ "questions": [] })),
        ("read", json!({ "file": "x" })),
    ] {
        assert!(matches!(run(tool, args, &c).await, Err(Error::Args(_))));
    }
    assert!(matches!(
        run("nope", json!({}), &c).await,
        Err(Error::Unknown(_))
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_parent_uses_native_target_for_files_and_shell_cwd() -> R {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    std::fs::create_dir_all(root.join("build/generated"))?;
    std::fs::write(root.join("config"), "root config")?;
    std::fs::write(root.join("build/config"), "native config")?;
    std::os::unix::fs::symlink("build/generated", root.join("link"))?;
    let path = root.join("link/../config");
    assert_eq!(std::fs::read_to_string(&path)?, "native config");
    let (ask, log) = answer(Reply::Cancel);
    let mut c = ctx(&root, ask);
    c.read = Some(Default::default());
    for p in ["link/../config".to_owned(), path.display().to_string()] {
        let out = run("read", json!({ "path": p }), &c).await?;
        assert_eq!(out.text, "1\tnative config\n");
        assert_eq!(out.file.ok_or("read file")?.0, root.join("build/config"));
    }
    for tool in ["write", "edit"] {
        let args = if tool == "write" {
            json!({ "path": "link/../config", "content": "written config" })
        } else {
            json!({ "path": "link/../config", "old": "written", "new": "edited" })
        };
        assert!(fail(&c, tool, args).await.contains("read it first"));
    }
    assert!(asked(&log).is_empty());
    c.read = Some([root.join("build/config")].into_iter().collect());
    run(
        "write",
        json!({ "path": "link/../config", "content": "written config" }),
        &c,
    )
    .await?;
    run(
        "edit",
        json!({ "path": "link/../config", "old": "written", "new": "edited" }),
        &c,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(&path)?, "edited config");
    assert_eq!(std::fs::read_to_string(root.join("config"))?, "root config");
    for cwd in [
        "link/..".to_owned(),
        root.join("link/..").display().to_string(),
    ] {
        let out = run("shell", json!({ "command": "pwd -P", "cwd": cwd }), &c).await?;
        assert_eq!(
            out.text,
            format!("{}\nExit code: 0", root.join("build").display())
        );
    }
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn symlink_parent_preserves_creation_and_path_errors() -> R {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    std::fs::create_dir_all(root.join("build/generated"))?;
    std::os::unix::fs::symlink("build/generated", root.join("link"))?;
    std::os::unix::fs::symlink("build/missing/../new/config", root.join("dangling"))?;
    let c = ctx(&root, answer(Reply::Cancel).0);
    for path in ["dangling", "link/../new/config", "link/../absent/../other"] {
        run("write", json!({ "path": path, "content": path }), &c).await?;
    }
    assert_eq!(
        std::fs::read_to_string(root.join("build/new/config"))?,
        "link/../new/config"
    );
    assert_eq!(
        std::fs::read_to_string(root.join("build/other"))?,
        "link/../absent/../other"
    );
    assert!(!root.join("new").exists());
    assert!(!root.join("other").exists());
    std::fs::write(root.join("config"), "unchanged")?;
    std::fs::write(root.join("file"), "not a directory")?;
    std::os::unix::fs::symlink("loop", root.join("loop"))?;
    for path in ["file/../config", "loop/../config"] {
        assert!(std::fs::read_to_string(root.join(path)).is_err());
        for (tool, args) in [
            ("read", json!({ "path": path })),
            ("write", json!({ "path": path, "content": "wrong" })),
            ("shell", json!({ "command": "pwd -P", "cwd": path })),
        ] {
            assert!(run(tool, args, &c).await.is_err(), "{tool}: {path}");
        }
    }
    assert_eq!(std::fs::read_to_string(root.join("config"))?, "unchanged");
    Ok(())
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn symlink_parent_follows_macos_tmp_before_parent() -> R {
    let dir = tempfile::tempdir_in("/tmp")?;
    let root = dir.path().canonicalize()?;
    std::fs::write(root.join("config"), "native config")?;
    let name = root.file_name().ok_or("temporary directory name")?;
    let path = std::path::PathBuf::from("/tmp/../tmp")
        .join(name)
        .join("config");
    assert_eq!(std::fs::read_to_string(&path)?, "native config");
    let mut c = ctx(&root, answer(Reply::Deny(None)).0);
    c.read = Some([root.join("config")].into_iter().collect());
    assert_eq!(
        run("read", json!({ "path": path }), &c).await?.text,
        "1\tnative config\n"
    );
    run("write", json!({ "path": path, "content": "updated" }), &c).await?;
    assert_eq!(std::fs::read_to_string(root.join("config"))?, "updated");
    let out = run(
        "shell",
        json!({ "command": "pwd -P", "cwd": path.parent() }),
        &c,
    )
    .await?;
    assert_eq!(out.text, format!("{}\nExit code: 0", root.display()));
    c.root = std::path::Path::new("/tmp/..").canonicalize()?;
    let out = run(
        "shell",
        json!({ "command": "pwd -P", "cwd": "/tmp/.." }),
        &c,
    )
    .await?;
    assert_eq!(out.text, format!("{}\nExit code: 0", c.root.display()));
    Ok(())
}

#[tokio::test]
async fn grep_and_glob_respect_gitignore_and_dotfiles() -> R {
    let dir = tempfile::tempdir()?;
    let files = [
        (".gitignore", "ignored.txt\n"),
        ("ignored.txt", "needle\n"),
        ("src/kept.rs", "hay\nNeedle here\n"),
        (".github/workflows/ci.yml", "needle\n"),
        (".git/config", "needle\n"),
    ];
    for (p, text) in files {
        let p = dir.path().join(p);
        std::fs::create_dir_all(p.parent().ok_or("parent")?)?;
        std::fs::write(p, text)?;
    }
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), ask);
    let text = |tool: &'static str, args: Value| {
        let c = &c;
        async move {
            let out = run(tool, args, c).await.map(|o| o.text).unwrap_or_default();
            let mut lines: Vec<String> = out.lines().map(str::to_owned).collect();
            lines.sort_unstable();
            lines
        }
    };

    assert_eq!(
        text("grep", json!({ "pattern": "needle", "i": true })).await,
        [
            ".github/workflows/ci.yml",
            "1:needle",
            "2:Needle here",
            "src/kept.rs"
        ]
    );
    assert_eq!(
        text("glob", json!({ "pattern": "**/*" })).await,
        [".github/workflows/ci.yml", ".gitignore", "src/kept.rs"]
    );
    for (pattern, expected) in [("*.rs", "src/kept.rs"), ("*.md", "no files match")] {
        assert_eq!(
            text("glob", json!({"pattern": pattern, "path": "src/kept.rs"})).await,
            [expected]
        );
    }
    assert!(asked(&log).is_empty());
    Ok(())
}

#[tokio::test]
async fn grep_keeps_file_and_result_limits() -> R {
    let dir = tempfile::tempdir()?;
    let oversized = dir.path().join("oversized.txt");
    std::fs::write(&oversized, "marker\n")?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&oversized)?
        .set_len(5 * 1024 * 1024 + 1)?;
    std::fs::write(dir.path().join("binary.txt"), b"marker\0\n")?;
    std::fs::write(dir.path().join("allowed.txt"), "marker\n".repeat(101))?;
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), ask);
    let output = run("grep", json!({ "pattern": "marker" }), &c).await?;
    assert!(output.text.starts_with("allowed.txt\n1:marker\n"));
    assert!(output.text.contains("\n100:marker\n(stopped at 100;"));
    assert!(!output.text.contains("101:marker"));
    assert!(!output.text.contains("oversized.txt"));
    assert!(!output.text.contains("binary.txt"));
    assert_eq!(output.metadata["truncated"], true);
    for (glob, text) in [
        (
            "oversized.txt",
            "no matches\n(skipped 1 file over 5 MB: oversized.txt; set path to one to search it)",
        ),
        ("binary.txt", "no matches"),
    ] {
        let output = run("grep", json!({ "pattern": "marker", "glob": glob }), &c).await?;
        assert_eq!(output.metadata["no_matches"], true);
        assert_eq!(output.text, text);
    }
    assert!(asked(&log).is_empty());
    Ok(())
}

#[tokio::test]
async fn grep_searches_a_named_large_file_and_a_folder_search_lists_what_it_skipped() -> R {
    let dir = tempfile::tempdir()?;
    let filler = format!("{}\n", "x".repeat(999));
    std::fs::write(
        dir.path().join("big.log"),
        format!("{}needle here\n", filler.repeat(6000)),
    )?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    let output = run(
        "grep",
        json!({ "pattern": "needle", "path": "big.log" }),
        &c,
    )
    .await?;
    assert_eq!(output.text, "big.log\n6001:needle here");
    assert_eq!(output.metadata["no_matches"], false);

    std::fs::write(dir.path().join("a.txt"), "needle\n")?;
    let output = run("grep", json!({ "pattern": "needle" }), &c).await?;
    assert_eq!(
        output.text,
        "a.txt\n1:needle\n(skipped 1 file over 5 MB: big.log; set path to one to search it)"
    );

    for i in 1..=5 {
        std::fs::File::create(dir.path().join(format!("big{i}")))?.set_len(6_000_000)?;
    }
    let output = run("grep", json!({ "pattern": "absent" }), &c).await?;
    assert_eq!(
        output.text,
        "no matches\n(skipped 6 files over 5 MB: big.log, big1, big2, big3, big4, ...; set path to one to search it)"
    );
    Ok(())
}

#[tokio::test]
async fn grep_says_when_a_named_file_is_binary_or_has_a_line_too_long_to_search() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("bin"), b"needle\0\n")?;
    let long = dir.path().join("long.txt");
    std::fs::write(&long, "needle".repeat(2000))?;
    std::fs::OpenOptions::new()
        .write(true)
        .open(&long)?
        .set_len(65 * 1024 * 1024)?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    assert_eq!(
        fail(&c, "grep", json!({ "pattern": "needle", "path": "bin" })).await,
        "bin is a binary file"
    );
    let output = run(
        "grep",
        json!({ "pattern": "needle", "path": "long.txt" }),
        &c,
    )
    .await?;
    assert!(output.text.starts_with("long.txt\n1:needle"));
    assert!(
        output
            .text
            .ends_with("\n(lines over 64 MB were searched only up to that size)")
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn a_named_pipe_is_refused_instead_of_blocking() -> R {
    let dir = tempfile::tempdir()?;
    let pipe = dir.path().join("pipe");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()?
            .success()
    );
    let mut c = ctx(dir.path(), answer(Reply::Cancel).0);
    c.read = Some(Default::default());
    let mut errs = Vec::new();
    for (tool, args) in [
        ("read", json!({ "path": "pipe" })),
        ("write", json!({ "path": "pipe", "content": "x" })),
        ("edit", json!({ "path": "pipe", "old": "a", "new": "b" })),
        ("grep", json!({ "path": "pipe", "pattern": "a" })),
    ] {
        let err = tokio::time::timeout(Duration::from_secs(1), fail(&c, tool, args)).await;
        errs.push((tool, err));
    }
    drop(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe)?,
    );
    for (tool, err) in errs {
        let err = err.map_err(|_| format!("{tool} blocked on the pipe"))?;
        assert_eq!(err, "pipe: not a regular file", "{tool}");
    }
    Ok(())
}

#[test]
fn a_patch_of_twenty_thousand_changed_lines_is_quick_and_applies() -> R {
    let dir = tempfile::tempdir()?;
    let lines = |word: &str| -> String { (0..20_000).map(|i| format!("{word} {i}\n")).collect() };
    let before = lines("before");
    let path = dir.path().join("big.txt");
    std::fs::write(&path, &before)?;
    let change = Change {
        path: "big.txt".into(),
        before: Some(before.into_bytes()),
        after: lines("after"),
    };
    let start = Instant::now();
    let patch = change.patch();
    let took = start.elapsed();
    assert!(took < Duration::from_secs(2), "took {took:?}");
    std::fs::write(dir.path().join("big.patch"), patch)?;
    let applied = std::process::Command::new("git")
        .args(["apply", "-p0", "big.patch"])
        .current_dir(dir.path())
        .output()?;
    assert!(
        applied.status.success(),
        "{}",
        String::from_utf8_lossy(&applied.stderr)
    );
    assert_eq!(std::fs::read_to_string(&path)?, change.after);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn grep_stops_walking_once_the_result_cap_is_reached() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "marker\n".repeat(150))?;
    std::fs::create_dir(dir.path().join("z"))?;
    let pipe = dir.path().join("z/.gitignore");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()?
            .success()
    );
    let c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        run("grep", json!({ "pattern": "marker" }), &c),
    )
    .await;
    drop(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe)?,
    );
    let output = res.map_err(|_| "grep did not stop at the cap")??;
    assert!(
        output.text.starts_with("a.txt\n1:marker\n"),
        "{}",
        output.text
    );
    assert!(output.text.contains("\n100:marker\n(stopped at 100;"));
    assert_eq!(output.metadata["truncated"], true);
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "linux"))]
#[tokio::test]
async fn shell_reports_terminal_job_control_stop() -> R {
    let dir = tempfile::tempdir()?;
    let c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    let err = fail(
        &c,
        "shell",
        json!({"command": "kill -TTOU $$; echo unexpected", "timeout": 3000}),
    )
    .await;
    assert!(
        err.contains("SIGTTOU") && err.contains("noninteractive"),
        "{err}"
    );
    Ok(())
}

#[tokio::test]
async fn shell_streams_output_and_reports_exits_signals_and_timeouts() -> R {
    let dir = tempfile::tempdir()?;
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    c.out = Some(tx);
    let out = run(
        "shell",
        json!({ "command": if cfg!(windows) { "[Console]::WriteLine('hi'); [Console]::Error.WriteLine('oops'); exit 3" } else { "echo hi; echo oops >&2; exit 3" } }),
        &c,
    )
    .await?;
    assert_eq!(out.exit, Some(3));
    assert_eq!(out.metadata["exit"], 3);
    assert_eq!(out.metadata["truncated"], false);
    assert!(out.metadata["output_bytes"].as_u64().is_some_and(|n| n > 0));
    assert!(out.text.contains("hi") && out.text.contains("oops"));
    assert!(out.text.ends_with("\nExit code: 3"));
    c.out = None;
    let (mut stdout, mut stderr) = (String::new(), String::new());
    while let Some(chunk) = rx.recv().await {
        match chunk.stream {
            plasma_tools::Stream::Stdout => stdout.push_str(&chunk.data),
            plasma_tools::Stream::Stderr => stderr.push_str(&chunk.data),
        }
    }
    assert_eq!(stdout.trim_end(), "hi");
    assert_eq!(stderr.trim_end(), "oops");

    let big = run(
        "shell",
        json!({ "command": if cfg!(windows) { r#"[Console]::Write(("y`n" * 2500000) + "done`n")"# } else { "yes | head -c 5000000; echo done" } }),
        &c,
    )
    .await?;
    assert_eq!(big.metadata["truncated"], true);
    assert_eq!(big.metadata["output_bytes"], 5_000_005);
    assert!(big.text.starts_with("(first ") && big.text.len() < 100 * 1024);
    assert!(big.text.ends_with("y\ndone\nExit code: 0"));

    let timeout = if cfg!(windows) { 3000 } else { 200 };
    let started = Instant::now();
    let res = run(
        "shell",
        json!({ "command": "echo partial; sleep 30", "timeout": timeout }),
        &c,
    )
    .await;
    assert!(started.elapsed() < Duration::from_millis(timeout + 3000));
    let err = res.err().ok_or("times out")?;
    assert!(matches!(err, Error::Timeout(..)), "{err}");
    let err = err.to_string();
    assert!(
        err.starts_with(&format!(
            "timed out after {timeout}ms; the process was killed. Retry with a larger timeout"
        )) && err.contains("partial"),
        "{err}"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn a_daemon_in_its_own_session_does_not_hold_the_shell_open() -> R {
    let dir = tempfile::tempdir()?;
    let c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    let command = r#"echo up; perl -MPOSIX -e 'POSIX::setsid(); open F, ">ready"; close F; sleep 8' & while [ ! -e ready ]; do sleep 0.05; done; exit 3"#;

    let started = Instant::now();
    let out = run("shell", json!({ "command": command }), &c).await?;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(out.exit, Some(3));
    assert!(out.text.starts_with("up\n"), "{}", out.text);
    assert!(out.text.ends_with("Exit code: 3"), "{}", out.text);

    std::fs::remove_file(dir.path().join("ready"))?;
    let started = Instant::now();
    let log = dir.path().join("task.log");
    let end = plasma_tools::shell_prepare_bg(
        json!({ "command": command }),
        &c,
        &log,
        CancellationToken::new(),
    )
    .await?()?
    .await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(end.exit, Some(3));
    assert!(!end.timed_out && !end.cancelled);
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn a_chatty_detached_child_does_not_turn_a_finished_shell_into_a_timeout() -> R {
    let dir = tempfile::tempdir()?;
    let c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    let command = r#"perl -MPOSIX -e '$|=1; POSIX::setsid(); open F, ">ready"; close F; for (1..160) { print "tick\n"; select(undef,undef,undef,0.05) }' & while [ ! -e ready ]; do sleep 0.05; done; exit 3"#;
    let input = json!({ "command": command, "timeout": 3000 });

    let started = Instant::now();
    let out = run("shell", input.clone(), &c).await?;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(out.exit, Some(3));
    assert!(out.text.ends_with("Exit code: 3"), "{}", out.text);

    std::fs::remove_file(dir.path().join("ready"))?;
    let started = Instant::now();
    let log = dir.path().join("task.log");
    let end =
        plasma_tools::shell_prepare_bg(input, &c, &log, CancellationToken::new()).await?()?.await;
    assert!(started.elapsed() < Duration::from_secs(2));
    assert_eq!(end.exit, Some(3));
    assert!(!end.timed_out && !end.cancelled);
    Ok(())
}

#[cfg(windows)]
#[tokio::test]
async fn a_background_child_is_killed_when_the_shell_exits() -> R {
    let dir = tempfile::tempdir()?;
    let c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    let command =
        "(Start-Process ping -ArgumentList '-n','30','127.0.0.1' -WindowStyle Hidden -PassThru).Id";
    let out = run("shell", json!({ "command": command }), &c).await?;
    assert_eq!(out.exit, Some(0), "{}", out.text);
    let pid: u32 = out.text.lines().next().unwrap_or_default().trim().parse()?;
    let probe = json!({ "command": format!("if (Get-Process -Id {pid} -ErrorAction SilentlyContinue) {{ exit 1 }}") });
    let started = Instant::now();
    loop {
        let out = run("shell", probe.clone(), &c).await?;
        if out.exit == Some(0) {
            return Ok(());
        }
        assert!(
            started.elapsed() < Duration::from_secs(5),
            "ping {pid} outlived the shell"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn shell_cwd_supports_subdirs_outside_paths_and_rejects_files() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("root");
    let other = base.path().join("other");
    std::fs::create_dir_all(root.join("sub"))?;
    std::fs::create_dir(&other)?;
    std::fs::write(root.join("f"), "x")?;
    let (ask, log) = answer(Reply::Cancel);
    let c = ctx(&root, ask);
    let pwd = if cfg!(windows) {
        "(Get-Location).Path"
    } else {
        "pwd"
    };
    for (cwd, expected) in [
        ("sub", root.join("sub")),
        (other.to_str().ok_or("non-UTF8 path")?, other.clone()),
    ] {
        let out = run("shell", json!({ "command": pwd, "cwd": cwd }), &c).await?;
        assert_eq!(out.exit, Some(0), "{}", out.text);
        assert_eq!(
            Path::new(out.text.lines().next().ok_or("no cwd")?).canonicalize()?,
            expected.canonicalize()?
        );
    }
    let err = fail(&c, "shell", json!({ "command": pwd, "cwd": "f" })).await;
    assert!(err.contains("is not a directory"), "{err}");
    assert!(asked(&log).is_empty());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn interrupting_shell_kills_its_children() -> R {
    let dir = tempfile::tempdir()?;
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), answer(Reply::Deny(None)).0);
    c.out = Some(tx);
    let cancel = c.cancel.clone();
    let cmd = json!({ "command": "sleep 30 & echo $!; wait" });
    let task = tokio::spawn(async move { run("shell", cmd, &c).await });
    let pid = rx
        .recv()
        .await
        .ok_or("pid is printed")?
        .data
        .trim()
        .to_owned();
    cancel.cancel();
    assert!(matches!(task.await?, Err(Error::Cancelled)));
    let alive = || {
        std::process::Command::new("kill")
            .args(["-0", &pid])
            .status()
            .is_ok_and(|s| s.success())
    };
    let deadline = Instant::now() + Duration::from_secs(3);
    while alive() && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(!alive(), "child {pid} survived the interrupt");
    Ok(())
}

#[test]
fn tool_specs_stay_within_the_token_budget() {
    let specs = all();
    let bytes: usize = specs
        .iter()
        .map(|s| s.name.len() + s.description.len() + s.schema.to_string().len())
        .sum();
    assert!(bytes < 10_000, "{bytes} bytes");
    assert!(specs.iter().all(|s| s.description.len() <= 300));
}

#[test]
fn only_a_lone_sleep_of_thirty_seconds_or_more_counts() {
    let long = |s: &str| plasma_tools::sleep_secs(s).is_some_and(|n| n >= 30.0);
    for s in "sleep 60,  sleep 30s  ,sleep 0.5h,sleep 45 && echo done".split(',') {
        assert!(long(s), "{s}");
    }
    for s in "sleep 29,sleep 60;,sleep 60 | cat,echo x; sleep 60,sleepy 60,sleep 60d".split(',') {
        assert!(!long(s), "{s}");
    }
}

#[tokio::test]
async fn read_slices_from_either_end_and_suggests_close_names() -> R {
    let dir = tempfile::tempdir()?;
    let body: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    std::fs::write(dir.path().join("a.txt"), body)?;
    std::fs::create_dir_all(dir.path().join("src/deep"))?;
    std::fs::write(dir.path().join("src/deep/lib.rs"), "x")?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    let read = |args: Value| {
        let c = &c;
        async move { run("read", args, c).await.map(|o| o.text) }
    };
    assert_eq!(
        read(json!({ "path": "a.txt", "offset": 2, "limit": 1 })).await?,
        "2\tl2\n(more lines; continue with offset 3)\n"
    );
    assert_eq!(
        read(json!({ "path": "a.txt", "offset": -3 })).await?,
        "28\tl28\n29\tl29\n30\tl30\n"
    );
    assert!(
        read(json!({ "path": "a.txt", "offset": -500 }))
            .await?
            .starts_with("1\tl1\n")
    );
    let past = read(json!({ "path": "a.txt", "offset": 99 })).await?;
    assert!(
        past.starts_with(
            "(offset 99 is past the end; the file has 30 lines; showing 11-30)\n11\tl11\n"
        ) && past.ends_with("30\tl30\n"),
        "{past}"
    );
    for (p, want) in [
        ("a.rs", "did you mean a.txt"),
        (
            "/elsewhere/src/deep/lib.rs",
            "the project has src/deep/lib.rs",
        ),
    ] {
        let msg = fail(&c, "read", json!({ "path": p })).await;
        assert!(
            msg.contains(&want.replace('/', std::path::MAIN_SEPARATOR_STR)),
            "{p}: {msg}"
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn macos_file_command(program: &str, args: &[&str], path: &Path) -> R<Vec<u8>> {
    let output = std::process::Command::new(program)
        .args(args)
        .arg(path)
        .output()?;
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(output.stdout)
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn atomic_writes_preserve_macos_acl_xattrs_and_resource_fork() -> R {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("target");
    std::fs::write(&path, "original content")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644))?;
    macos_file_command("/bin/chmod", &["+a", "user:nobody deny read"], &path)?;
    macos_file_command("/usr/bin/xattr", &["-w", "plasma.test", "metadata"], &path)?;
    macos_file_command(
        "/usr/bin/xattr",
        &["-wx", "com.apple.ResourceFork", "010203040506"],
        &path,
    )?;
    let acl = |path: &Path| -> R<String> {
        let output = macos_file_command("/bin/ls", &["-len"], path)?;
        Ok(String::from_utf8(output)?.lines().skip(1).collect())
    };
    let before = acl(&path)?;
    assert!(
        before.contains(" deny read"),
        "fixture did not install the expected deny-read ACL: {before:?}"
    );
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    for (tool, args) in [
        ("write", json!({ "path": "target", "content": "new" })),
        (
            "edit",
            json!({ "path": "target", "old": "original content", "new": "new" }),
        ),
    ] {
        let out = run(tool, args, &c).await?;
        assert_eq!(std::fs::read_to_string(&path)?, "new");
        for restore_original in [false, true] {
            if restore_original {
                restore(out.change.as_ref().ok_or("overwrite returns a change")?).await?;
                assert_eq!(std::fs::read_to_string(&path)?, "original content");
            }
            assert_eq!(acl(&path)?, before);
            assert_eq!(
                std::fs::metadata(&path)?.permissions().mode() & 0o7777,
                0o644
            );
            assert_eq!(
                macos_file_command("/usr/bin/xattr", &["-p", "plasma.test"], &path)?,
                b"metadata\n"
            );
            assert_eq!(
                String::from_utf8(macos_file_command(
                    "/usr/bin/xattr",
                    &["-px", "com.apple.ResourceFork"],
                    &path
                )?)?
                .split_whitespace()
                .collect::<Vec<_>>(),
                ["01", "02", "03", "04", "05", "06"]
            );
        }
    }
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn metadata_copy_failure_preserves_original_and_cleans_up() -> R {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("target");
    std::fs::write(&path, "original content")?;
    macos_file_command("/usr/bin/xattr", &["-w", "plasma.test", "metadata"], &path)?;
    macos_file_command("/bin/chmod", &["+a", "everyone deny readextattr"], &path)?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    for (tool, args) in [
        ("write", json!({ "path": "target", "content": "new" })),
        (
            "edit",
            json!({ "path": "target", "old": "original content", "new": "new" }),
        ),
    ] {
        assert!(matches!(run(tool, args, &c).await, Err(Error::Failed(_))));
        assert_eq!(std::fs::read_to_string(&path)?, "original content");
        assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
        assert!(
            String::from_utf8(macos_file_command("/bin/ls", &["-le"], &path)?)?
                .contains("deny readextattr")
        );
    }
    macos_file_command("/bin/chmod", &["-N"], &path)?;
    assert_eq!(
        macos_file_command("/usr/bin/xattr", &["-p", "plasma.test"], &path)?,
        b"metadata\n"
    );
    Ok(())
}

#[tokio::test]
async fn edit_replaces_the_whole_newline_at_a_match_boundary() -> R {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("boundary");
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    for (before, old, new, after) in [
        ("a\r\né", "\né", "\nÉ", "a\r\nÉ"),
        ("a\né", "\né", "\nÉ", "a\nÉ"),
        ("a\r\né", "\r\né", "\r\nÉ", "a\r\nÉ"),
        ("a\r\né!", "\né", "É", "aÉ!"),
        ("a\r\né\né!", "\né", "\nÉ", "a\r\nÉ\nÉ!"),
    ] {
        std::fs::write(&path, before)?;
        run(
            "edit",
            json!({ "path": "boundary", "old": old, "new": new, "all": true }),
            &c,
        )
        .await?;
        assert_eq!(std::fs::read(&path)?, after.as_bytes(), "{before:?}");
    }
    Ok(())
}

#[tokio::test]
async fn edit_preserves_crlf_and_read_handles_oversized_single_lines() -> R {
    let dir = tempfile::tempdir()?;
    let crlf = dir.path().join("win.txt");
    std::fs::write(&crlf, "one\r\ntwo\r\nthree\r\ntwo\r\nthree\r\n")?;
    let c = ctx(dir.path(), answer(Reply::Cancel).0);
    run(
        "edit",
        json!({ "path": "win.txt", "old": "one\ntwo", "new": "one\nTWO" }),
        &c,
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(&crlf)?,
        "one\r\nTWO\r\nthree\r\ntwo\r\nthree\r\n"
    );
    run(
        "edit",
        json!({ "path": "win.txt", "old": "three\n", "new": "THREE\n", "all": true }),
        &c,
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(&crlf)?,
        "one\r\nTWO\r\nTHREE\r\ntwo\r\nTHREE\r\n"
    );

    let long = format!("{}\nshort\n", "€".repeat(3_000));
    std::fs::write(dir.path().join("long.txt"), long)?;
    let out = run("read", json!({ "path": "long.txt" }), &c).await?;
    assert_eq!(out.metadata["truncated"], true);
    let lines: Vec<&str> = out.text.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].starts_with("1\t€"));
    assert!(lines[0].ends_with('…'));
    assert_eq!(lines[0].chars().count(), 2 + 2000 + 1);
    assert_eq!(lines[1], "2\tshort");
    Ok(())
}

#[tokio::test]
async fn confine_writes_refuses_outside_paths_while_allowing_inside_writes_and_outside_reads() -> R
{
    let base = tempfile::tempdir()?;
    let wt = base.path().join("wt");
    let sibling = base.path().join("wt-sibling");
    std::fs::create_dir_all(&wt)?;
    std::fs::create_dir_all(&sibling)?;
    let wt_real = std::fs::canonicalize(&wt)?;
    let names_worktree = |err: &str| {
        err.split_once("write outside worktree ")
            .and_then(|(_, s)| s.split_once(" is not allowed;").map(|(root, _)| root))
            .and_then(|s| std::fs::canonicalize(s).ok())
            .as_ref()
            == Some(&wt_real)
    };

    let outside_file = sibling.join("main.txt");
    std::fs::write(&outside_file, "main-original\n")?;
    let inside_file = wt.join("local.txt");
    std::fs::write(&inside_file, "local-original\n")?;

    let mut c = ctx(&wt, answer(Reply::Cancel).0);
    c.confine_writes = true;

    let read_out = run("read", json!({ "path": outside_file }), &c).await?;
    assert!(read_out.text.contains("main-original"), "{}", read_out.text);

    let err = fail(
        &c,
        "write",
        json!({ "path": outside_file, "content": "pwned\n" }),
    )
    .await;
    assert!(names_worktree(&err), "{err}");
    let err = fail(
        &c,
        "edit",
        json!({ "path": outside_file, "old": "main-original", "new": "pwned" }),
    )
    .await;
    assert!(names_worktree(&err), "{err}");
    let outside_new = sibling.join("brand/new.txt");
    let err = fail(
        &c,
        "write",
        json!({ "path": outside_new, "content": "nope\n" }),
    )
    .await;
    assert!(err.contains("write outside worktree"), "{err}");
    assert!(!outside_new.exists());

    for path in [
        "../wt-sibling/main.txt",
        "../wt-sibling/created.txt",
        "missing/../../wt-sibling/created.txt",
    ] {
        let err = fail(&c, "write", json!({ "path": path, "content": "nope\n" })).await;
        assert!(err.contains("write outside worktree"), "{path}: {err}");
    }
    let err = fail(
        &c,
        "edit",
        json!({ "path": "../wt-sibling/main.txt", "old": "main-original", "new": "pwned" }),
    )
    .await;
    assert!(err.contains("write outside worktree"), "{err}");
    assert_eq!(std::fs::read_to_string(&outside_file)?, "main-original\n");

    run(
        "write",
        json!({ "path": "nested/new.txt", "content": "hello\n" }),
        &c,
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(wt.join("nested/new.txt"))?,
        "hello\n"
    );

    run(
        "edit",
        json!({ "path": inside_file, "old": "local-original", "new": "local-edited" }),
        &c,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(&inside_file)?, "local-edited\n");

    let abs_inside_new = wt.join("abs_inside.txt");
    run(
        "write",
        json!({ "path": abs_inside_new, "content": "ok\n" }),
        &c,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(&abs_inside_new)?, "ok\n");

    let shell_err = run("shell", json!({ "command": "pwd", "cwd": sibling }), &c)
        .await
        .err()
        .ok_or("expected shell cwd outside worktree to fail")?;
    assert!(
        shell_err.to_string().contains("outside worktree"),
        "unexpected error: {shell_err}"
    );

    c.confine_writes = false;
    run(
        "write",
        json!({ "path": outside_file, "content": "allowed-when-unconfined\n" }),
        &c,
    )
    .await?;
    assert_eq!(
        std::fs::read_to_string(&outside_file)?,
        "allowed-when-unconfined\n"
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn confine_writes_refuses_symlinks_pointing_outside_root() -> R {
    use std::os::unix::fs::symlink;

    let base = tempfile::tempdir()?;
    let wt = base.path().join("wt");
    let outside = base.path().join("outside");
    std::fs::create_dir_all(&wt)?;
    std::fs::create_dir_all(&outside)?;
    let wt_real = std::fs::canonicalize(&wt)?;

    let outside_file = outside.join("secret.txt");
    std::fs::write(&outside_file, "untouched\n")?;
    let inside_file = wt.join("inside.txt");
    std::fs::write(&inside_file, "before\n")?;

    symlink(&outside_file, wt.join("link_file"))?;
    symlink(&outside, wt.join("link_dir"))?;
    symlink(outside.join("dangling_new.txt"), wt.join("dangling_out"))?;
    symlink("inside.txt", wt.join("link_inside"))?;

    let mut c = ctx(&wt, answer(Reply::Cancel).0);
    c.confine_writes = true;

    for (tool, args) in [
        ("write", json!({ "path": "link_file", "content": "bad\n" })),
        (
            "edit",
            json!({ "path": "link_file", "old": "untouched", "new": "bad" }),
        ),
        (
            "write",
            json!({ "path": "link_dir/new.txt", "content": "bad\n" }),
        ),
        (
            "write",
            json!({ "path": "link_dir/nested/new.txt", "content": "bad\n" }),
        ),
        (
            "write",
            json!({ "path": "dangling_out", "content": "bad\n" }),
        ),
    ] {
        let err = fail(&c, tool, args).await;
        assert!(
            err.contains("write outside worktree") && err.contains(&wt_real.display().to_string()),
            "{tool}: {err}"
        );
    }
    assert_eq!(std::fs::read_to_string(&outside_file)?, "untouched\n");
    assert!(!outside.join("new.txt").exists());
    assert!(!outside.join("dangling_new.txt").exists());

    let out = run("read", json!({ "path": "link_file" }), &c).await?;
    assert!(out.text.contains("untouched"), "{}", out.text);

    run(
        "edit",
        json!({ "path": "link_inside", "old": "before", "new": "after" }),
        &c,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(&inside_file)?, "after\n");
    Ok(())
}
