use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use plasma_tools::{Action, Ask, Ctx, Error, Reply, Request, Rule, Rules, all, restore, run};
use serde_json::{Value, json};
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

fn asked_outside(log: &Log) -> bool {
    matches!(
        asked(log).first(),
        Some(Request::Permission { outside: true, .. })
    )
}

async fn fail(c: &Ctx, tool: &str, args: Value) -> String {
    run(tool, args, c)
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default()
}

#[test]
fn rules_rank_deny_then_ask_then_allow_and_exact_rules_are_literal() -> R {
    let rules = Rules::new(vec![
        Rule::new("*", "*", Action::Allow)?,
        Rule::new("shell", "git push*", Action::Ask)?,
        Rule::new("shell", "rm *", Action::Deny)?,
    ]);
    assert_eq!(
        rules.evaluate("shell", "git push origin"),
        Some(Action::Ask)
    );
    assert_eq!(rules.evaluate("shell", "rm -rf x"), Some(Action::Deny));
    assert_eq!(rules.evaluate("shell", "git status"), Some(Action::Allow));
    assert_eq!(Rules::default().evaluate("shell", "ls"), None);
    let subject = r"printf 'a\n' > out[1]*.txt \";
    let rules = Rules::new(vec![Rule::exact("shell", subject, Action::Allow)?]);
    assert_eq!(rules.evaluate("shell", subject), Some(Action::Allow));
    assert_eq!(rules.evaluate("shell", r"printf 'an' > out1x.txt "), None);
    Ok(())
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
async fn edits_and_writes_restore_and_binary_is_refused() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "one\ntwo\nthree\n")?;
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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
async fn edit_rejects_ambiguous_and_missing_matches() -> R {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("x.txt"), "x x x")?;
    std::fs::write(dir.path().join("b.rs"), "}\n}\n}")?;
    std::fs::write(
        dir.path().join("a.rs"),
        "fn main() {\n    let total = compute(1, 2);\n    println!(\"{total}\");\n}\n",
    )?;
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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
    let c = ctx(dir.path(), Rules::default(), ask);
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
async fn paths_and_symlinks_out_of_the_root_ask_first() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("proj");
    std::fs::create_dir(&root)?;
    std::fs::write(base.path().join("outside.txt"), "secret")?;
    std::os::unix::fs::symlink(base.path().join("outside.txt"), root.join("link"))?;
    std::os::unix::fs::symlink("../gone.txt", root.join("dangling"))?;
    let rules = Rules::new(vec![
        Rule::new("read", "*", Action::Allow)?,
        Rule::new("write", "*", Action::Allow)?,
    ]);

    for (tool, args) in [
        ("read", json!({ "path": "../outside.txt" })),
        ("read", json!({ "path": "link" })),
        ("write", json!({ "path": "dangling", "content": "x" })),
    ] {
        let (ask, log) = answer(Reply::Deny(None));
        let c = ctx(&root, rules.clone(), ask);
        let err = fail(&c, tool, args.clone()).await;
        assert!(err.contains("outside the project root"), "{args}: {err}");
        assert!(asked_outside(&log), "{args}");
    }
    assert!(!base.path().join("gone.txt").exists());

    let c = ctx(&root, Rules::default(), answer(Reply::Allow).0);
    assert_eq!(
        run("read", json!({ "path": "link" }), &c).await?.text,
        "1\tsecret\n"
    );
    Ok(())
}

#[tokio::test]
async fn grep_and_glob_respect_gitignore_dotfiles_and_read_denies() -> R {
    let dir = tempfile::tempdir()?;
    let files = [
        (".gitignore", "ignored.txt\n"),
        ("ignored.txt", "needle\n"),
        ("src/kept.rs", "hay\nNeedle here\n"),
        (".github/workflows/ci.yml", "needle\n"),
        (".git/config", "needle\n"),
        ("keys/secret.txt", "needle\n"),
    ];
    for (p, text) in files {
        let p = dir.path().join(p);
        std::fs::create_dir_all(p.parent().ok_or("parent")?)?;
        std::fs::write(p, text)?;
    }
    let rules = Rules::new(vec![Rule::new("read", "keys/*", Action::Deny)?]);
    let c = ctx(dir.path(), rules, answer(Reply::Allow).0);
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
    Ok(())
}

#[tokio::test]
async fn shell_streams_output_and_reports_exits_signals_and_timeouts() -> R {
    let dir = tempfile::tempdir()?;
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), allow_shell()?, answer(Reply::Deny(None)).0);
    c.out = Some(tx);
    let out = run(
        "shell",
        json!({ "command": "echo hi; echo oops >&2; exit 3" }),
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
    let mut streamed = String::new();
    while let Some(chunk) = rx.recv().await {
        streamed.push_str(&chunk.data);
    }
    assert!(streamed.contains("hi") && streamed.contains("oops"));

    let big = run(
        "shell",
        json!({ "command": "yes | head -c 5000000; echo done" }),
        &c,
    )
    .await?;
    assert_eq!(big.metadata["truncated"], true);
    assert_eq!(big.metadata["output_bytes"], 5_000_005);
    assert!(big.text.starts_with("(first ") && big.text.len() < 100 * 1024);
    assert!(big.text.ends_with("y\ndone\nExit code: 0"));

    let started = Instant::now();
    let res = run(
        "shell",
        json!({ "command": "echo partial; sleep 5", "timeout": 200 }),
        &c,
    )
    .await;
    assert!(started.elapsed() < Duration::from_secs(3));
    let err = res.err().ok_or("times out")?;
    assert!(matches!(err, Error::Timeout(..)), "{err}");
    let err = err.to_string();
    assert!(
        err.starts_with(
            "timed out after 200ms; the process was killed. Retry with a larger timeout"
        ) && err.contains("partial"),
        "{err}"
    );
    Ok(())
}

#[tokio::test]
async fn shell_cwd_outside_the_root_asks_even_when_shell_is_allowed() -> R {
    let base = tempfile::tempdir()?;
    let root = base.path().join("root");
    let other = base.path().join("other");
    std::fs::create_dir_all(root.join("sub"))?;
    std::fs::create_dir(&other)?;
    std::fs::write(root.join("f"), "x")?;
    let (ask, log) = answer(Reply::Allow);
    let c = ctx(&root, allow_shell()?, ask);
    let out = run("shell", json!({ "command": "pwd", "cwd": "sub" }), &c).await?;
    assert!(out.text.contains("/sub\n"), "{}", out.text);
    assert!(asked(&log).is_empty());
    let err = fail(&c, "shell", json!({ "command": "pwd", "cwd": "f" })).await;
    assert!(err.contains("is not a directory"), "{err}");

    let cwd = other.display().to_string();
    let out = run("shell", json!({ "command": "pwd", "cwd": cwd }), &c).await?;
    assert!(out.text.contains("/other\n"), "{}", out.text);
    assert!(asked_outside(&log));
    let c = ctx(&root, allow_shell()?, answer(Reply::Deny(None)).0);
    assert!(matches!(
        run("shell", json!({ "command": "pwd", "cwd": cwd }), &c).await,
        Err(Error::Denied(_))
    ));
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn interrupting_shell_kills_its_children() -> R {
    let dir = tempfile::tempdir()?;
    let (tx, mut rx) = mpsc::channel(16);
    let mut c = ctx(dir.path(), allow_shell()?, answer(Reply::Deny(None)).0);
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

#[tokio::test]
async fn a_prefix_allow_rule_asks_for_a_chained_command() -> R {
    let dir = tempfile::tempdir()?;
    let mut rules = Rules::new(vec![Rule::new("shell", "echo hi*", Action::Allow)?]);
    rules.push(Rule::exact("shell", "echo a; echo b", Action::Allow)?);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), rules, ask);
    run("shell", json!({ "command": "echo hi" }), &c).await?;
    run("shell", json!({ "command": "echo a; echo b" }), &c).await?;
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
    use plasma_tools::is_long_sleep as long;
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
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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
        assert!(msg.contains(want), "{p}: {msg}");
    }
    Ok(())
}
