use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plasma_tools::{Action, Ask, Ctx, Error, Reply, Request, Rule, Rules, all, restore, run, vcs};
use serde_json::json;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

type R<T = ()> = Result<T, Box<dyn std::error::Error>>;
type Log = Arc<Mutex<Vec<Request>>>;

fn ctx(root: &Path, rules: Rules, ask: Ask) -> Ctx {
    Ctx {
        root: root.to_path_buf(),
        cwd: root.to_path_buf(),
        rules,
        cancel: CancellationToken::new(),
        ask,
        out: None,
        read: None,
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

fn allow_shell() -> R<Rules> {
    Ok(Rules::new(vec![Rule::new("shell", "*", Action::Allow)?]))
}

fn asked(log: &Log) -> Vec<Request> {
    log.lock().map(|l| l.clone()).unwrap_or_default()
}

#[tokio::test]
async fn yolo_bypasses_prompts_but_not_denies() -> R {
    let root = tempfile::tempdir()?;
    let outside = tempfile::tempdir()?;
    let path = outside.path().join("file");
    std::fs::write(&path, "outside")?;
    let (ask, log) = answer(Reply::Deny(None));
    let mut rules = Rules::new(vec![Rule::new("read", "*", Action::Ask)?]);
    rules.set_yolo(true);
    let mut c = ctx(root.path(), rules, ask);
    run("read", json!({ "path": path }), &c).await?;
    run("shell", json!({ "command": "true; true" }), &c).await?;
    assert!(asked(&log).is_empty());
    c.rules.push(Rule::new("read", "*", Action::Deny)?);
    assert!(matches!(
        run("read", json!({ "path": path }), &c).await,
        Err(Error::Denied(_))
    ));
    Ok(())
}

#[tokio::test]
async fn read_edit_diff_and_restore() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n")?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);

    let read = run(
        "read",
        json!({ "path": "a.txt", "offset": 2, "limit": 1 }),
        &c,
    )
    .await?;
    assert_eq!(read.text, "2\ttwo\n(more lines; continue with offset 3)\n");

    let edit = run(
        "edit",
        json!({ "path": "a.txt", "old": "two", "new": "2" }),
        &c,
    )
    .await?;
    let change = edit.change.ok_or("edit returns a change")?;
    assert!(change.patch().contains("-two\n+2\n"), "{}", change.patch());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt"))?,
        "one\n2\nthree\n"
    );

    restore(&change).await?;
    assert_eq!(
        std::fs::read_to_string(dir.path().join("a.txt"))?,
        "one\ntwo\nthree\n"
    );
    Ok(())
}

#[tokio::test]
async fn a_new_file_restores_to_absent_and_binary_is_refused() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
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
    let err = run("read", json!({ "path": "bin" }), &c)
        .await
        .err()
        .ok_or("binary read fails")?;
    assert!(err.to_string().contains("binary"), "{err}");
    Ok(())
}

#[tokio::test]
async fn edit_rejects_a_non_unique_match_unless_all() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "x x x")?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    let err = run(
        "edit",
        json!({ "path": "a.txt", "old": "x", "new": "y" }),
        &c,
    )
    .await
    .err()
    .ok_or("ambiguous edit fails")?;
    assert!(err.to_string().contains("matches 3 places"), "{err}");
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt"))?, "x x x");

    run(
        "edit",
        json!({ "path": "a.txt", "old": "x", "new": "y", "all": true }),
        &c,
    )
    .await?;
    assert_eq!(std::fs::read_to_string(dir.path().join("a.txt"))?, "y y y");
    Ok(())
}

#[tokio::test]
async fn a_deny_rule_beats_an_allow_rule() -> R {
    let dir = tempfile::tempdir()?;
    let mut rules = allow_shell()?;
    rules.push(Rule::new("shell", "rm *", Action::Deny)?);
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(dir.path(), rules, ask);
    let err = run("shell", json!({ "command": "rm -rf x" }), &c)
        .await
        .err()
        .ok_or("denied")?;
    assert!(matches!(err, Error::Denied(_)), "{err}");
    assert!(err.to_string().contains("rm -rf x"), "{err}");
    assert!(asked(&log).is_empty());
    Ok(())
}

#[test]
fn ask_beats_allow_and_unmatched_rules_fall_through() -> R {
    let rules = Rules::new(vec![
        Rule::new("*", "*", Action::Allow)?,
        Rule::new("shell", "git push*", Action::Ask)?,
    ]);
    assert_eq!(
        rules.evaluate("shell", "git push origin"),
        Some(Action::Ask)
    );
    assert_eq!(rules.evaluate("shell", "git status"), Some(Action::Allow));
    assert_eq!(Rules::default().evaluate("shell", "ls"), None);
    assert!(matches!(
        Rule::new("shell", "[", Action::Deny),
        Err(Error::Rule(_))
    ));
    Ok(())
}

#[tokio::test]
async fn parallel_permission_requests_resolve_independently() -> R {
    let dir = tempfile::tempdir()?;
    let ask: Ask = Arc::new(|req| {
        Box::pin(async move {
            match req {
                Request::Permission { subject, .. } if subject == "a.txt" => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    Reply::Allow
                }
                _ => Reply::Deny(None),
            }
        })
    });
    let c = ctx(dir.path(), Rules::default(), ask);
    let (a, b) = tokio::join!(
        run("write", json!({ "path": "a.txt", "content": "a" }), &c),
        run("write", json!({ "path": "b.txt", "content": "b" }), &c),
    );
    assert!(a.is_ok());
    assert!(matches!(b, Err(Error::Denied(_))));
    assert!(dir.path().join("a.txt").exists());
    assert!(!dir.path().join("b.txt").exists());
    Ok(())
}

#[tokio::test]
async fn a_cancelled_question_is_a_typed_outcome() -> R {
    let dir = tempfile::tempdir()?;
    let args = json!({ "questions": [{ "question": "Which?", "options": ["a", "b"] }] });

    let (ask, log) = answer(Reply::Cancel);
    let c = ctx(dir.path(), Rules::default(), ask);
    assert!(matches!(
        run("question", args.clone(), &c).await,
        Err(Error::Cancelled)
    ));
    assert_eq!(asked(&log), vec![Request::Question(args.clone())]);

    let (ask, _) = answer(Reply::Answer(json!([["a"]])));
    let c = ctx(dir.path(), Rules::default(), ask);
    assert_eq!(run("question", args, &c).await?.text, r#"[["a"]]"#);

    let bad = json!({ "questions": [] });
    assert!(matches!(
        run("question", bad, &c).await,
        Err(Error::Args(_))
    ));
    Ok(())
}

#[tokio::test]
async fn a_path_outside_the_root_asks_and_a_refusal_is_actionable() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("proj");
    std::fs::create_dir(&root)?;
    std::fs::write(base.path().join("outside.txt"), "secret")?;
    let rules = Rules::new(vec![Rule::new("read", "*", Action::Allow)?]);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(&root, rules, ask);

    let err = run("read", json!({ "path": "../outside.txt" }), &c)
        .await
        .err()
        .ok_or("outside read is refused")?;
    assert!(
        err.to_string().contains("outside the project root"),
        "{err}"
    );
    assert!(matches!(
        asked(&log).first(),
        Some(Request::Permission { outside: true, .. })
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn a_symlink_out_of_the_root_asks_before_it_is_followed() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("proj");
    std::fs::create_dir(&root)?;
    std::fs::write(base.path().join("outside.txt"), "secret")?;
    std::os::unix::fs::symlink(base.path().join("outside.txt"), root.join("link"))?;

    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(&root, Rules::default(), ask);
    assert!(matches!(
        run("read", json!({ "path": "link" }), &c).await,
        Err(Error::Denied(_))
    ));
    assert!(matches!(
        asked(&log).first(),
        Some(Request::Permission { outside: true, .. })
    ));

    let (ask, _) = answer(Reply::Allow);
    let c = ctx(&root, Rules::default(), ask);
    assert_eq!(
        run("read", json!({ "path": "link" }), &c).await?.text,
        "1\tsecret\n"
    );
    Ok(())
}

#[tokio::test]
async fn grep_and_glob_respect_gitignore() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join(".gitignore"), "ignored.txt\n")?;
    std::fs::write(dir.path().join("ignored.txt"), "needle\n")?;
    std::fs::create_dir(dir.path().join("src"))?;
    std::fs::write(dir.path().join("src/kept.rs"), "hay\nNeedle here\n")?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);

    let hits = run("grep", json!({ "pattern": "needle", "i": true }), &c)
        .await?
        .text;
    assert_eq!(hits, "src/kept.rs\n2:Needle here");
    let hits = run("grep", json!({ "pattern": "needle", "glob": "*.txt" }), &c)
        .await?
        .text;
    assert_eq!(hits, "no matches");

    let files = run("glob", json!({ "pattern": "**/*.txt" }), &c)
        .await?
        .text;
    assert_eq!(files, "no files match");
    let files = run("glob", json!({ "pattern": "*.rs", "path": "src" }), &c)
        .await?
        .text;
    assert_eq!(files, "src/kept.rs");
    Ok(())
}

#[tokio::test]
async fn shell_streams_output_and_reports_the_exit_code() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Deny(None));
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), allow_shell()?, ask);
    c.out = Some(tx);
    let out = run(
        "shell",
        json!({ "command": "echo hi; echo oops >&2; exit 3" }),
        &c,
    )
    .await?;
    assert_eq!(out.exit, Some(3));
    assert!(
        out.text.contains("hi")
            && out.text.contains("oops")
            && out.text.ends_with("\nExit code: 3")
    );
    drop(c);
    let mut streamed = String::new();
    while let Some(chunk) = rx.recv().await {
        streamed.push_str(&chunk.data);
    }
    assert!(streamed.contains("hi") && streamed.contains("oops"));
    Ok(())
}

#[tokio::test]
async fn shell_cwd_inside_the_root_runs_there_without_asking() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir(dir.path().join("sub"))?;
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), allow_shell()?, ask);
    let out = run("shell", json!({ "command": "pwd", "cwd": "sub" }), &c).await?;
    assert!(out.text.contains("/sub\n"), "{}", out.text);
    assert!(asked(&log).is_empty());
    Ok(())
}

#[tokio::test]
async fn shell_cwd_outside_the_root_asks_even_when_shell_is_allowed() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("root");
    let other = base.path().join("other");
    std::fs::create_dir(&root)?;
    std::fs::create_dir(&other)?;
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(&root, allow_shell()?, ask);
    let cwd = other.display().to_string();
    let out = run("shell", json!({ "command": "pwd", "cwd": cwd }), &c).await?;
    assert!(out.text.contains("/other\n"), "{}", out.text);
    assert!(matches!(
        asked(&log).first(),
        Some(Request::Permission { outside: true, .. })
    ));
    let (ask, _) = answer(Reply::Deny(None));
    let c = ctx(&root, allow_shell()?, ask);
    let err = run(
        "shell",
        json!({ "command": "pwd", "cwd": other.display().to_string() }),
        &c,
    )
    .await
    .err()
    .ok_or("a refused outside cwd must fail")?;
    assert!(matches!(err, Error::Denied(_)));
    Ok(())
}

#[tokio::test]
async fn shell_cwd_must_be_a_directory() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("f"), "x")?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), allow_shell()?, ask);
    let err = run("shell", json!({ "command": "pwd", "cwd": "f" }), &c)
        .await
        .err()
        .ok_or("a file is not a cwd")?;
    assert!(err.to_string().contains("is not a directory"));
    Ok(())
}

#[tokio::test]
async fn shell_timeout_kills_the_process() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), allow_shell()?, ask);
    let started = Instant::now();
    let res = run("shell", json!({ "command": "sleep 5", "timeout": 200 }), &c).await;
    assert!(matches!(res, Err(Error::Timeout(..))));
    assert!(started.elapsed() < Duration::from_secs(3));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn interrupting_shell_kills_its_children() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Deny(None));
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), allow_shell()?, ask);
    c.out = Some(tx);
    let cancel = c.cancel.clone();
    let task = tokio::spawn(async move {
        run(
            "shell",
            json!({ "command": "sleep 30 & echo $!; wait" }),
            &c,
        )
        .await
    });
    let chunk = rx.recv().await.ok_or("pid is printed")?;
    let pid = chunk.data.trim().to_string();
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

#[tokio::test]
async fn vcs_status_and_diff_are_read_only_views() -> R {
    let dir = tempfile::tempdir()?;
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(["-c", "core.hooksPath=/dev/null", "-C"])
            .arg(dir.path())
            .args(args)
            .output()
    };
    git(&["init", "-q"])?;
    std::fs::write(dir.path().join("a.txt"), "one\n")?;
    git(&["add", "a.txt"])?;
    git(&["commit", "-qm", "init"])?;
    std::fs::write(dir.path().join("a.txt"), "two\n")?;

    let status = vcs::status(dir.path()).await?;
    assert!(status.contains(" M a.txt"), "{status}");
    let diff = vcs::diff(dir.path(), Some("a.txt")).await?;
    assert!(diff.contains("-one\n+two"), "{diff}");
    Ok(())
}

#[tokio::test]
async fn unknown_tools_and_bad_arguments_are_typed_errors() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    assert!(matches!(
        run("nope", json!({}), &c).await,
        Err(Error::Unknown(_))
    ));
    assert!(matches!(
        run("read", json!({ "file": "x" }), &c).await,
        Err(Error::Args(_))
    ));
    Ok(())
}

#[test]
fn tool_specs_stay_within_the_token_budget() -> R {
    let specs = all();
    let bytes: usize = specs
        .iter()
        .map(|s| s.name.len() + s.description.len() + s.schema.to_string().len())
        .sum();
    println!("tool specs: {} tools, {bytes} bytes", specs.len());
    assert!(bytes < 10_000, "{bytes} bytes");
    assert!(specs.iter().all(|s| s.description.len() <= 300));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn a_dangling_symlink_out_of_the_root_asks_before_a_write() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("proj");
    std::fs::create_dir(&root)?;
    std::os::unix::fs::symlink("../outside.txt", root.join("link"))?;
    let rules = Rules::new(vec![Rule::new("write", "*", Action::Allow)?]);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(&root, rules, ask);
    let res = run("write", json!({ "path": "link", "content": "x" }), &c).await;
    assert!(matches!(res, Err(Error::Denied(_))), "{res:?}");
    assert!(matches!(
        asked(&log).first(),
        Some(Request::Permission { outside: true, .. })
    ));
    assert!(!base.path().join("outside.txt").exists());
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn dropping_a_shell_call_kills_its_children() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Deny(None));
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), allow_shell()?, ask);
    c.out = Some(tx);
    let task = tokio::spawn(async move {
        run(
            "shell",
            json!({ "command": "sleep 30 & echo $!; wait" }),
            &c,
        )
        .await
    });
    let chunk = rx.recv().await.ok_or("pid is printed")?;
    let pid = chunk.data.trim().to_string();
    task.abort();
    let _ = task.await;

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
    assert!(!alive(), "child {pid} survived the dropped call");
    Ok(())
}

#[tokio::test]
async fn a_prefix_allow_rule_asks_for_a_chained_command() -> R {
    let dir = tempfile::tempdir()?;
    let mut rules = Rules::new(vec![Rule::new("shell", "echo hi*", Action::Allow)?]);
    rules.push(Rule::exact("shell", "echo a; echo b", Action::Allow)?);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), rules, ask);
    assert_eq!(
        run("shell", json!({ "command": "echo hi" }), &c)
            .await?
            .text,
        "hi\nExit code: 0"
    );
    assert_eq!(
        run("shell", json!({ "command": "echo a; echo b" }), &c)
            .await?
            .text,
        "a\nb\nExit code: 0"
    );
    assert!(asked(&log).is_empty());
    let chained = [
        "echo hi; echo x",
        "echo hi && echo x",
        "echo hi | sh",
        "echo hi `id`",
        "echo hi $(id)",
        "echo hi > f",
        "echo hi < f",
        "echo hi\nid",
    ];
    for cmd in chained {
        let res = run("shell", json!({ "command": cmd }), &c).await;
        assert!(matches!(res, Err(Error::Denied(_))), "{cmd}: {res:?}");
    }
    assert_eq!(asked(&log).len(), chained.len());
    Ok(())
}

#[tokio::test]
async fn grep_and_glob_see_dotfiles_and_skip_read_denied_files() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir_all(dir.path().join(".github/workflows"))?;
    std::fs::create_dir(dir.path().join(".git"))?;
    std::fs::write(dir.path().join(".github/workflows/ci.yml"), "needle\n")?;
    std::fs::write(dir.path().join(".env.example"), "needle\n")?;
    std::fs::write(dir.path().join(".git/config"), "needle\n")?;
    std::fs::create_dir(dir.path().join("keys"))?;
    std::fs::write(dir.path().join("keys/secret.txt"), "needle\n")?;
    let rules = Rules::new(vec![Rule::new("read", "keys/*", Action::Deny)?]);
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), rules, ask);

    let hits = run("grep", json!({ "pattern": "needle" }), &c).await?.text;
    let mut hits: Vec<&str> = hits.lines().collect();
    hits.sort_unstable();
    assert_eq!(
        hits,
        [
            ".env.example",
            ".github/workflows/ci.yml",
            "1:needle",
            "1:needle"
        ]
    );
    let files = run("glob", json!({ "pattern": "**/*" }), &c).await?.text;
    let mut files: Vec<&str> = files.lines().collect();
    files.sort_unstable();
    assert_eq!(files, [".env.example", ".github/workflows/ci.yml"]);
    Ok(())
}

#[tokio::test]
async fn large_output_keeps_running_and_failures_keep_the_tail() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), allow_shell()?, ask);
    let out = run(
        "shell",
        json!({ "command": "yes | head -c 5000000; echo done" }),
        &c,
    )
    .await?;
    assert!(out.text.starts_with("(first "), "{}", &out.text[..40]);
    assert!(out.text.ends_with("y\ndone\nExit code: 0"));
    assert!(out.text.len() < 100 * 1024);

    let err = run(
        "shell",
        json!({ "command": "echo partial; sleep 5", "timeout": 300 }),
        &c,
    )
    .await
    .err()
    .ok_or("times out")?;
    assert!(matches!(err, Error::Timeout(..)), "{err}");
    assert!(err.to_string().contains("partial"), "{err}");
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn read_stops_at_the_end_of_the_range() -> R {
    let dir = tempfile::tempdir()?;
    let fifo = dir.path().join("fifo");
    let made = std::process::Command::new("mkfifo").arg(&fifo).status()?;
    assert!(made.success());
    let w = fifo.clone();
    std::thread::spawn(move || {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&w) {
            let _ = f.write_all(b"a\nb\nc\n");
            std::thread::sleep(Duration::from_secs(5));
        }
    });
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    let out = tokio::time::timeout(
        Duration::from_secs(2),
        run("read", json!({ "path": "fifo", "limit": 1 }), &c),
    )
    .await??;
    assert_eq!(out.text, "1\ta\n(more lines; continue with offset 2)\n");
    Ok(())
}

#[tokio::test]
async fn edit_counts_overlapping_matches() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.rs"), "}\n}\n}")?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    let err = run(
        "edit",
        json!({ "path": "a.rs", "old": "}\n}", "new": "}" }),
        &c,
    )
    .await
    .err()
    .ok_or("ambiguous edit fails")?;
    assert!(err.to_string().contains("matches 2 places"), "{err}");
    Ok(())
}

#[test]
fn an_exact_rule_matches_backslashes_and_glob_characters_literally() -> R {
    let subject = r"printf 'a\n' > out[1]*.txt \";
    let rules = Rules::new(vec![Rule::exact("shell", subject, Action::Allow)?]);
    assert_eq!(rules.evaluate("shell", subject), Some(Action::Allow));
    assert_eq!(rules.evaluate("shell", r"printf 'an' > out1x.txt "), None);
    Ok(())
}

#[test]
fn only_a_lone_sleep_of_thirty_seconds_or_more_counts() {
    use plasma_tools::is_long_sleep as long;
    assert!(long("sleep 60"));
    assert!(long("  sleep 30s  "));
    assert!(long("sleep 1m"));
    assert!(long("sleep 0.5h"));
    assert!(long("sleep 60; git diff --stat"));
    assert!(long("sleep 45 && echo done"));
    assert!(!long("sleep 29"));
    assert!(!long("sleep 1"));
    assert!(!long("sleep 60;"));
    assert!(!long("sleep"));
    assert!(!long("sleep 60 | cat"));
    assert!(!long("echo x; sleep 60"));
    assert!(!long("sleepy 60"));
    assert!(!long("sleep 60d"));
}

#[tokio::test]
async fn read_counts_from_the_end_and_recovers_past_it() -> R {
    let dir = tempfile::tempdir()?;
    let body: String = (1..=30).map(|i| format!("l{i}\n")).collect();
    std::fs::write(dir.path().join("a.txt"), body)?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    let tail = run("read", json!({ "path": "a.txt", "offset": -3 }), &c).await?;
    assert_eq!(tail.text, "28\tl28\n29\tl29\n30\tl30\n");
    let all = run("read", json!({ "path": "a.txt", "offset": -500 }), &c).await?;
    assert!(all.text.starts_with("1\tl1\n") && all.text.ends_with("30\tl30\n"));
    let past = run("read", json!({ "path": "a.txt", "offset": 99 }), &c).await?;
    assert!(
        past.text.starts_with(
            "(offset 99 is past the end; the file has 30 lines; showing 11-30)\n11\tl11\n"
        ),
        "{}",
        past.text
    );
    assert!(past.text.ends_with("30\tl30\n"));
    Ok(())
}

#[tokio::test]
async fn read_of_a_missing_file_suggests_close_names() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::create_dir_all(dir.path().join("src/deep"))?;
    std::fs::write(dir.path().join("README.md"), "x")?;
    std::fs::write(dir.path().join("main.rs"), "x")?;
    std::fs::write(dir.path().join("src/deep/lib.rs"), "x")?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    let msg = |p: &str| {
        let c = &c;
        let p = p.to_owned();
        async move {
            run("read", json!({ "path": p }), c)
                .await
                .map_err(|e| e.to_string())
                .err()
                .unwrap_or_default()
        }
    };
    assert!(msg("ReadMe.txt").await.contains("did you mean README.md"));
    assert!(msg("main.py").await.contains("did you mean main.rs"));
    assert!(msg("mian.rs").await.contains("did you mean main.rs"));
    let nope = msg("src/gone/lib.rs").await;
    assert!(
        nope.contains("folder src/gone does not exist, the nearest existing folder is src")
            && !nope.contains("the project has src/deep/lib.rs"),
        "{nope}"
    );
    let abs = msg("/elsewhere/src/deep/lib.rs").await;
    assert!(abs.contains("the project has src/deep/lib.rs"), "{abs}");
    Ok(())
}

#[tokio::test]
async fn edit_that_misses_shows_the_closest_lines_or_the_applied_change() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(
        dir.path().join("a.rs"),
        "fn main() {\n    let total = compute(1, 2);\n    println!(\"{total}\");\n}\n",
    )?;
    let (ask, _) = answer(Reply::Allow);
    let c = ctx(dir.path(), Rules::default(), ask);
    run("read", json!({ "path": "a.rs" }), &c).await?;
    let err = run(
        "edit",
        json!({ "path": "a.rs", "old": "    let total = compute(1, 3);", "new": "    let total = 7;" }),
        &c,
    )
    .await
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(
        err.contains("old text not found in a.rs; closest lines:\n")
            && err.contains("2\t    let total = compute(1, 2);"),
        "{err}"
    );
    let done = run(
        "edit",
        json!({ "path": "a.rs", "old": "    let total = compute(9, 9);", "new": "    println!(\"{total}\");" }),
        &c,
    )
    .await
    .err()
    .map(|e| e.to_string())
    .unwrap_or_default();
    assert!(done.contains("already contains the new text"), "{done}");
    Ok(())
}

#[tokio::test]
async fn shell_reports_signals_timeouts_and_the_bash_alias() -> R {
    let dir = tempfile::tempdir()?;
    let (ask, _) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), allow_shell()?, ask);
    let ok = run("bash", json!({ "command": "echo hi" }), &c).await?;
    assert_eq!(ok.text, "hi\nExit code: 0");
    let killed = run("shell", json!({ "command": "kill -TERM $$" }), &c).await?;
    assert!(
        killed.text.ends_with("Exit code: killed by SIGTERM"),
        "{}",
        killed.text
    );
    let err = run("shell", json!({ "command": "sleep 5", "timeout": 100 }), &c)
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(
        err.starts_with(
            "timed out after 100ms; the process was killed. Retry with a larger timeout"
        ),
        "{err}"
    );
    Ok(())
}
