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

const HIDDEN: &[&str] = &[
    "ls; touch f",
    "ls && touch f",
    "false || touch f",
    "ls | touch f",
    "ls & touch f",
    "ls\ntouch f",
    "echo $(touch f)",
    "echo `touch f`",
    "(touch f)",
    "FOO=1 touch f",
    "FOO=\"a b\" BAR='c d' touch f",
    "ls && FOO=1 touch f",
    "echo `echo $(touch f)`",
    "if true; then touch f; fi",
    "{ touch f; }",
    "time touch f",
    "ls;touch f",
    "  touch f",
    "bash -c 'touch f'",
    "bash -lc \"touch f\"",
    "sh -c 'echo hi; touch f'",
    "sh -c \"sh -c 'touch f'\"",
    "eval touch f",
    "eval 'touch f'",
    "echo f | xargs touch",
    "echo f | xargs -n1 touch",
    "find . -maxdepth 0 -exec touch f {} +",
    "find . -maxdepth 0 -exec touch f {} \\;",
    "find . -maxdepth 0 -mindepth 0 -type d -name . -not -name x -not -name y -exec touch f {} +",
    "env FOO=1 touch f",
    "env -i FOO=1 BAR=2 touch f",
    "timeout 5 touch f",
    "nice -n 5 touch f",
    "stdbuf -oL touch f",
    "command touch f",
    "nohup touch f",
    "/usr/bin/env touch f",
    "/usr/bin/touch f",
    "\\touch f",
    "'touch' f",
    "\"touch\" f",
    "t\\ouch f",
    "touch\tf",
    "touch\\\n f",
    ">log touch f",
    "> log touch f",
    "2>&1 touch f",
    "FOO=1 2>/dev/null touch f",
    "FOO=\"a&b\" touch f",
    "FOO='a;b' touch f",
    "echo hi | FOO=\"x|y\" touch f",
    "echo 'x; touch f",
    "bash -c \"touch f",
    "echo \"x\" \"a; touch f",
    "echo é; touch f",
    "FOO=é touch f",
    "echo \"日本語\"; touch f",
    "bash -c 'echo é; touch f'",
    "echo 'é' && sh -c \"touch f\"",
    "echo hi | sh -c 'cat; touch f'",
];

const HIDDEN_PUSH: &[&str] = &[
    "bash -lc 'git push'",
    "sh -c \"git push\"",
    "zsh -c 'git push'",
    "dash -c 'git push origin main'",
    "/bin/bash -c 'git push'",
    "bash -c \"echo hi; git push\"",
    "bash -c 'git push' && echo done",
    "eval git push",
    "eval 'git push'",
    "eval \"echo hi; git push\"",
    "echo x | xargs git push",
    "xargs -I{} git push {}",
    "find . -exec git push {} +",
    "env FOO=1 git push",
    "env -i A=1 B=2 git push",
    "timeout 5 git push",
    "timeout -s KILL 5 git push",
    "nice -n 5 git push",
    "sudo -u root git push",
    "sudo -u root -g wheel -E -n git push",
    "doas git push",
    "doas -u root git push",
    "setsid git push",
    "stdbuf -oL -eL git push",
    "watch git push",
    "watch -n 5 'git push'",
    "su -c 'git push' root",
    "ionice -c3 git push",
    "sudo -u root bash -c 'git push'",
    "xargs -I{} sh -c 'git push {}'",
    "find . -exec sh -c 'git push' \\;",
    "nohup sh -c 'git push' &",
    "sh -c \"sh -c 'git push'\"",
    "sh -c 'sh -c \"git push\"'",
    "sh -c \"echo \\\"a\\\"; git push\"",
    "/usr/bin/git push",
    "\\git push",
    "'git' push",
    "\"git\" push",
    "g\\it push",
    "/usr/bin/\"git\" push",
    "sudo /usr/bin/git push",
    "/usr/bin/sudo git push",
    "\\sudo -u root git push",
    "FOO=\"a&b\" git push",
    "FOO='a;b' git push",
    "echo hi; FOO=\"a|b\" git push",
    "git  push",
    "git\tpush",
    "git \\\n push",
    ">log git push",
    "> log git push",
    "2>&1 git push",
    "&>log git push",
    "FOO=1 >log 2>&1 git push",
    "ls &&>log git push",
    "bash -c \"git push",
    "bash -c 'x; git push",
    "echo 'x; git push",
    "é; git push",
    "FOO=é git push",
    "bash -c 'echo é; git push'",
    "echo \"日本語\" | sudo git push",
    "git push \\\n",
    "echo ok 2>&1 && git push",
    "ls 2>&1; git push",
];

const FORCE: &[&str] = &[
    "git push --force",
    "git push \\\n --force",
    "git  push  --force",
    "git\tpush\t--force",
    "bash -c 'git push --force'",
    "sudo -u root git push --force",
    "/usr/bin/git push --force",
    ">log git push --force",
    "FOO=\"a&b\" git push --force",
    "git push\\\n --force",
    "xargs git push --force",
    "env FOO=1 git push --force",
    "eval git push --force",
    "touch a; git push -f; git push --force",
];

const PLAIN: &[&str] = &[
    "ls; echo hi",
    "echo a && echo b | cat",
    "echo $(echo hi)",
    "FOO=1 echo touch",
    "echo \"touched f\"",
    "echo git touch f",
    "echo 'git push is great'",
    "echo \"touch is great\"",
    "printf '%s\\n' 'git push'",
    "echo 'touch f is a command'",
    "bash -c 'echo hi'",
    "sh -c \"echo hi; echo there\"",
    "eval echo hi",
    "timeout 5 echo hi",
    "echo f | xargs echo",
    "find . -maxdepth 0 -exec echo {} +",
    "env FOO=1 echo hi",
    "FOO=\"a&b\" echo hi",
    "FOO='a;b' echo hi",
    "echo hi 2>&1 | cat",
    "echo hi >out 2>&1",
    "echo hi &>out",
    "echo  a   b",
    "echo\ta",
    "echo a \\\n b",
    "echo \"touch f",
    "echo 'git push",
    "echo 'é; ü'",
    "echo \"日本語 $(echo 語)\"",
    "FOO=é echo hi",
    "/bin/echo hi",
    "\\echo hi",
];

fn misses<'a>(rules: &Rules, cmds: &[&'a str], want: Action) -> Vec<&'a str> {
    cmds.iter()
        .copied()
        .filter(|cmd| rules.evaluate("shell", cmd) != Some(want))
        .collect()
}

#[test]
fn a_deny_rule_matches_each_part_of_a_chained_shell_command() -> R {
    let rules = Rules::new(vec![
        Rule::new("shell", "*", Action::Allow)?,
        Rule::new("shell", "touch *", Action::Deny)?,
        Rule::new("shell", "git push*", Action::Deny)?,
    ]);
    assert_eq!(misses(&rules, HIDDEN, Action::Deny), Vec::<&str>::new());
    assert_eq!(
        misses(&rules, HIDDEN_PUSH, Action::Deny),
        Vec::<&str>::new()
    );
    assert_eq!(misses(&rules, FORCE, Action::Deny), Vec::<&str>::new());
    for cmd in [
        "git add . && git push",
        "git add .\ngit push origin main",
        "ls; GIT_SSH=x git push",
        "echo $(git push)",
    ] {
        assert_eq!(rules.evaluate("shell", cmd), Some(Action::Deny), "{cmd:?}");
    }
    assert_eq!(misses(&rules, PLAIN, Action::Allow), Vec::<&str>::new());
    assert_eq!(rules.evaluate("read", "touch f; touch g"), None);
    Ok(())
}

#[tokio::test]
async fn a_chained_command_cannot_dodge_a_deny_rule_even_under_yolo() -> R {
    for yolo in [false, true] {
        let dir = tempfile::tempdir()?;
        let mut rules = Rules::new(vec![
            Rule::new("shell", "*", Action::Allow)?,
            Rule::new("shell", "touch *", Action::Deny)?,
        ]);
        rules.set_yolo(yolo);
        let (ask, log) = answer(Reply::Allow);
        let c = ctx(dir.path(), rules, ask);
        for cmd in HIDDEN {
            let res = run("shell", json!({ "command": cmd }), &c).await;
            assert!(matches!(res, Err(Error::Denied(_))), "{cmd:?}: {res:?}");
            assert!(!dir.path().join("f").exists(), "{cmd:?} ran");
        }
        for cmd in PLAIN {
            let res = run("shell", json!({ "command": cmd }), &c).await;
            assert!(res.is_ok(), "{cmd:?}: {res:?}");
        }
        assert!(asked(&log).is_empty());
    }
    Ok(())
}

#[test]
fn an_ask_rule_matches_each_part_of_a_chained_shell_command() -> R {
    let rules = Rules::new(vec![
        Rule::new("shell", "*", Action::Allow)?,
        Rule::new("shell", "touch *", Action::Ask)?,
        Rule::new("shell", "git push*", Action::Ask)?,
        Rule::new("shell", "git push --force*", Action::Deny)?,
    ]);
    assert_eq!(misses(&rules, HIDDEN, Action::Ask), Vec::<&str>::new());
    assert_eq!(misses(&rules, HIDDEN_PUSH, Action::Ask), Vec::<&str>::new());
    for cmd in [
        "git add . && git push",
        "git add .\ngit push origin main",
        "ls; GIT_SSH=x git push",
        "echo $(git push)",
    ] {
        assert_eq!(rules.evaluate("shell", cmd), Some(Action::Ask), "{cmd:?}");
    }
    assert_eq!(misses(&rules, PLAIN, Action::Allow), Vec::<&str>::new());
    assert_eq!(misses(&rules, FORCE, Action::Deny), Vec::<&str>::new());
    let rules = Rules::new(vec![Rule::new("shell", "touch *", Action::Ask)?]);
    assert_eq!(rules.evaluate("shell", "ls; touch f"), Some(Action::Ask));
    assert_eq!(rules.evaluate("shell", "ls; echo"), None);
    Ok(())
}

#[tokio::test]
async fn a_chained_command_cannot_dodge_an_ask_rule_but_yolo_skips_it() -> R {
    for yolo in [false, true] {
        let dir = tempfile::tempdir()?;
        let mut rules = Rules::new(vec![
            Rule::new("shell", "*", Action::Allow)?,
            Rule::new("shell", "touch *", Action::Ask)?,
        ]);
        rules.set_yolo(yolo);
        let (ask, log) = answer(Reply::Deny(None));
        let c = ctx(dir.path(), rules, ask);
        for cmd in HIDDEN {
            let res = run("shell", json!({ "command": cmd }), &c).await;
            if yolo {
                assert!(res.is_ok(), "{cmd:?}: {res:?}");
            } else {
                assert!(matches!(res, Err(Error::Denied(_))), "{cmd:?}: {res:?}");
            }
        }
        for cmd in PLAIN {
            let res = run("shell", json!({ "command": cmd }), &c).await;
            assert!(res.is_ok(), "{cmd:?}: {res:?}");
        }
        if yolo {
            assert!(asked(&log).is_empty());
            assert!(dir.path().join("f").exists());
        } else {
            assert_eq!(asked(&log).len(), HIDDEN.len());
            assert!(!dir.path().join("f").exists());
        }
    }
    Ok(())
}

#[test]
fn quoted_text_is_matched_only_where_a_separator_or_wrapper_exposes_a_command() -> R {
    let rules = Rules::new(vec![
        Rule::new("shell", "*", Action::Allow)?,
        Rule::new("shell", "git push*", Action::Deny)?,
    ]);
    for cmd in [
        "echo 'git push is great'",
        "grep 'git push' log",
        "timeout 5 grep 'git push' log",
        "sudo grep \"git push\" /var/log/x",
        "find . -name 'git push*' -print",
    ] {
        assert_eq!(rules.evaluate("shell", cmd), Some(Action::Allow), "{cmd:?}");
    }
    for cmd in [
        "echo \"ok; git push\"",
        "echo 'a' && echo \"b | git push\"",
        "timeout 5 echo git push",
    ] {
        assert_eq!(rules.evaluate("shell", cmd), Some(Action::Deny), "{cmd:?}");
    }
    Ok(())
}

#[test]
fn oversized_or_deeply_wrapped_commands_take_the_strictest_rule_instead_of_being_skipped() -> R {
    let deny = Rules::new(vec![
        Rule::new("shell", "*", Action::Allow)?,
        Rule::new("shell", "rm *", Action::Deny)?,
    ]);
    let ask = Rules::new(vec![
        Rule::new("shell", "*", Action::Allow)?,
        Rule::new("shell", "rm *", Action::Ask)?,
    ]);
    let allow = allow_shell()?;
    let none = Rules::default();
    let big = "echo a;".repeat(200_000);
    let many = "a;".repeat(100_000);
    let words = format!("{}echo hi", "A=1 ".repeat(100));
    let wraps = format!("{}echo hi", "env ".repeat(100));
    let mut deep = "echo hi".to_string();
    for _ in 0..8 {
        deep = format!("sh -c '{}'", deep.replace('\'', "'\\''"));
    }
    let long_word = "x".repeat(2 << 20);
    for cmd in [&big, &many, &words, &wraps, &deep, &long_word] {
        assert_eq!(
            deny.evaluate("shell", cmd),
            Some(Action::Deny),
            "{}",
            &cmd[..cmd.len().min(40)]
        );
        assert_eq!(
            ask.evaluate("shell", cmd),
            Some(Action::Ask),
            "{}",
            &cmd[..cmd.len().min(40)]
        );
        assert_eq!(allow.evaluate("shell", cmd), Some(Action::Allow));
        assert_eq!(none.evaluate("shell", cmd), None);
    }
    let ok = format!("{}echo hi", "A=1 ".repeat(30));
    assert_eq!(deny.evaluate("shell", &ok), Some(Action::Allow));
    let mut shallow = "echo hi".to_string();
    for _ in 0..2 {
        shallow = format!("sh -c '{}'", shallow.replace('\'', "'\\''"));
    }
    assert_eq!(deny.evaluate("shell", &shallow), Some(Action::Allow));
    let hidden = shallow.replace("echo hi", "rm x");
    assert_eq!(deny.evaluate("shell", &hidden), Some(Action::Deny));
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

#[cfg(unix)]
#[tokio::test]
async fn atomic_writes_preserve_modes_symlinks_and_read_first() -> R {
    use std::os::unix::fs::{PermissionsExt, symlink};

    let dir = tempfile::tempdir()?;
    let path = dir.path().join("target");
    std::fs::write(&path, "one")?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o751))?;
    symlink("target", dir.path().join("link"))?;
    let mut c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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
        assert_eq!(change.before.as_deref(), Some(before));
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
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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
    let (ask, log) = answer(Reply::Allow);
    let mut c = ctx(&root, allow_shell()?, ask);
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
    let c = ctx(&root, Rules::default(), answer(Reply::Allow).0);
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

#[cfg(unix)]
#[tokio::test]
async fn symlink_parent_checks_resolved_permissions_and_root_escape() -> R {
    let dir = tempfile::tempdir()?;
    let base = dir.path().canonicalize()?;
    let root = base.join("project");
    std::fs::create_dir_all(root.join("build/generated"))?;
    std::fs::create_dir(base.join("generated"))?;
    std::fs::write(root.join("build/config"), "inside")?;
    std::fs::write(base.join("config"), "outside")?;
    std::os::unix::fs::symlink("build/generated", root.join("link"))?;
    std::os::unix::fs::symlink("../generated", root.join("escape"))?;
    let rules = Rules::new(vec![
        Rule::new("*", "*", Action::Allow)?,
        Rule::new("read", "build/config", Action::Deny)?,
        Rule::new("write", "build/config", Action::Deny)?,
        Rule::new("edit", "build/config", Action::Deny)?,
    ]);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(&root, rules, ask);
    for (tool, args) in [
        ("read", json!({ "path": "link/../config" })),
        (
            "write",
            json!({ "path": "link/../config", "content": "wrong" }),
        ),
        (
            "edit",
            json!({ "path": "link/../config", "old": "inside", "new": "wrong" }),
        ),
    ] {
        assert!(matches!(run(tool, args, &c).await, Err(Error::Denied(_))));
    }
    assert!(asked(&log).is_empty());
    for (tool, args) in [
        ("read", json!({ "path": "escape/../config" })),
        (
            "write",
            json!({ "path": "escape/../new/config", "content": "wrong" }),
        ),
        ("shell", json!({ "command": "pwd -P", "cwd": "escape/.." })),
    ] {
        assert!(matches!(run(tool, args, &c).await, Err(Error::Denied(_))));
    }
    assert_eq!(asked(&log).len(), 3);
    assert!(
        asked(&log)
            .iter()
            .all(|req| matches!(req, Request::Permission { outside: true, .. }))
    );
    assert_eq!(std::fs::read_to_string(base.join("config"))?, "outside");
    assert_eq!(
        std::fs::read_to_string(root.join("build/config"))?,
        "inside"
    );
    assert!(!base.join("new").exists());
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
    let rules = Rules::new(vec![Rule::new("*", "*", Action::Allow)?]);
    let mut c = ctx(&root, rules, answer(Reply::Deny(None)).0);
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
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), rules, ask);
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
    assert!(asked(&log).is_empty());
    Ok(())
}

#[tokio::test]
async fn grep_checks_explicit_read_asks_before_opening_candidates() -> R {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("protected.txt");
    std::fs::write(dir.path().join("allowed.txt"), "allowed-marker\n")?;
    for (reply, yolo) in [
        (Reply::Deny(None), false),
        (Reply::Allow, false),
        (Reply::Cancel, false),
        (Reply::Deny(None), true),
    ] {
        std::fs::write(&path, "protected-marker\n")?;
        let (answer, log) = answer(reply.clone());
        let protected = path.clone();
        let ask: Ask = Arc::new(move |req| {
            let reply = answer(req);
            let protected = protected.clone();
            Box::pin(async move {
                tokio::task::yield_now().await;
                let reply = reply.await;
                if reply == Reply::Allow {
                    assert!(
                        tokio::fs::write(protected, "approved-marker\n")
                            .await
                            .is_ok()
                    );
                }
                reply
            })
        });
        let mut rules = Rules::new(vec![Rule::new("read", "protected.txt", Action::Ask)?]);
        rules.set_yolo(yolo);
        let c = ctx(dir.path(), rules, ask);
        let result = run("grep", json!({ "pattern": "marker" }), &c).await;
        if yolo || reply == Reply::Allow {
            let text = result?.text;
            assert!(text.contains("allowed.txt\n1:allowed-marker"), "{text}");
            if yolo {
                assert!(text.contains("protected.txt\n1:protected-marker"), "{text}");
            } else {
                assert!(text.contains("protected.txt\n1:approved-marker"), "{text}");
                assert!(!text.contains("protected-marker"), "{text}");
            }
        } else if reply == Reply::Cancel {
            assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
        } else {
            assert!(matches!(result, Err(Error::Denied(_))), "{result:?}");
        }
        let expected = if yolo {
            vec![]
        } else {
            vec![Request::Permission {
                tool: "read".into(),
                subject: "protected.txt".into(),
                outside: false,
            }]
        };
        assert_eq!(asked(&log), expected);
        run("glob", json!({ "pattern": "*.txt" }), &c).await?;
        assert_eq!(asked(&log), expected);
        run(
            "grep",
            json!({ "pattern": "marker", "glob": "allowed.txt" }),
            &c,
        )
        .await?;
        assert_eq!(asked(&log), expected);
    }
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
    let rules = Rules::new(vec![Rule::new("read", "oversized.txt", Action::Ask)?]);
    let (ask, log) = answer(Reply::Deny(None));
    let c = ctx(dir.path(), rules, ask);
    let output = run("grep", json!({ "pattern": "marker" }), &c).await?;
    assert!(output.text.starts_with("allowed.txt\n1:marker\n"));
    assert!(output.text.contains("\n100:marker\n(stopped at 100;"));
    assert!(!output.text.contains("101:marker"));
    assert!(!output.text.contains("oversized.txt"));
    assert!(!output.text.contains("binary.txt"));
    assert_eq!(output.metadata["truncated"], true);
    for glob in ["oversized.txt", "binary.txt"] {
        let output = run("grep", json!({ "pattern": "marker", "glob": glob }), &c).await?;
        assert_eq!(output.metadata["no_matches"], true);
    }
    assert!(asked(&log).is_empty());
    Ok(())
}

/// The walk blocks on `z/.gitignore`, a pipe nobody writes to. A search that
/// collects every candidate before it reads one never returns; one that
/// streams them stops at the result cap, before the walk gets there.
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
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Deny(None)).0);
    let res = tokio::time::timeout(
        Duration::from_secs(5),
        run("grep", json!({ "pattern": "marker" }), &c),
    )
    .await;
    // Opening the pipe for writing lets a blocked walk finish.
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

/// The walk blocks in `open()` on `z/.gitignore`. A search that waits for the
/// walk never returns; one with a deadline returns what it found and says so.
#[cfg(unix)]
#[tokio::test]
async fn glob_and_grep_return_partial_results_when_the_walk_blocks() -> R {
    plasma_tools::set_walk_wait(Duration::from_millis(500));
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("a.txt"), "marker\n")?;
    std::fs::create_dir(dir.path().join("z"))?;
    let pipe = dir.path().join("z/.gitignore");
    assert!(
        std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()?
            .success()
    );
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Deny(None)).0);
    for (tool, args) in [
        ("glob", json!({ "pattern": "*.txt" })),
        ("grep", json!({ "pattern": "marker" })),
    ] {
        let start = Instant::now();
        let res = tokio::time::timeout(Duration::from_secs(10), run(tool, args, &c)).await;
        let took = start.elapsed();
        let output = match res {
            Ok(res) => res?,
            Err(_) => {
                drop(
                    std::fs::OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&pipe)?,
                );
                return Err(format!("{tool} never returned").into());
            }
        };
        assert!(took < Duration::from_secs(5), "{tool} took {took:?}");
        assert!(output.text.contains("a.txt"), "{}", output.text);
        assert!(output.text.contains("walk timed out at"), "{}", output.text);
        assert_eq!(output.metadata["timed_out"], true);
    }
    drop(
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&pipe)?,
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

#[cfg(unix)]
#[tokio::test]
async fn a_daemon_in_its_own_session_does_not_hold_the_shell_open() -> R {
    let dir = tempfile::tempdir()?;
    let c = ctx(dir.path(), allow_shell()?, answer(Reply::Deny(None)).0);
    // The shell waits for the daemon to leave its process group, or the group
    // kill at exit would take it too.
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
    let end = plasma_tools::shell_start_bg(
        json!({ "command": command }),
        &c,
        &log,
        CancellationToken::new(),
    )
    .await?
    .await;
    assert!(started.elapsed() < Duration::from_secs(4));
    assert_eq!(end.exit, Some(3));
    assert!(!end.timed_out && !end.cancelled);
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
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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
    let c = ctx(dir.path(), Rules::default(), answer(Reply::Allow).0);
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

#[test]
fn ansi_c_quoting_and_macos_case_do_not_bypass_a_deny_rule() -> R {
    let deny = Rules::new(vec![
        Rule::new("shell", "*", Action::Allow)?,
        Rule::new("shell", "rm *", Action::Deny)?,
    ]);
    for cmd in ["$'rm' -rf x", "bash -c $'rm -rf x'", "$\"rm\" -rf x"] {
        assert_eq!(deny.evaluate("shell", cmd), Some(Action::Deny), "{cmd:?}");
    }
    #[cfg(target_os = "macos")]
    for cmd in ["RM -rf x", "/bin/Rm -rf x", "sh -c 'RM -rf x'"] {
        assert_eq!(deny.evaluate("shell", cmd), Some(Action::Deny), "{cmd:?}");
    }
    assert_eq!(deny.evaluate("shell", "echo $'a'"), Some(Action::Allow));
    Ok(())
}
