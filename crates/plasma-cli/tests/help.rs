mod common;

use std::process::Output;

type R<T = ()> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

const SECTIONS: [&str; 5] = ["Start:", "Run:", "Inspect:", "Configure:", "Options:"];

const COMMANDS: &[&str] = &[
    "run", "sandbox", "ask", "acp", "doctor", "init", "config", "login", "logout", "mcp",
];

fn plasma(env: &common::TestEnv, args: &[&str]) -> R<Output> {
    Ok(env.cmd().args(args).output()?)
}

fn text(env: &common::TestEnv, args: &[&str]) -> R<String> {
    let out = plasma(env, args)?;
    assert!(out.status.success(), "{args:?}: {:?}", out.status);
    assert!(out.stderr.is_empty(), "{args:?} wrote to stderr");
    let out = String::from_utf8(out.stdout)?;
    assert!(out.lines().any(|l| l == "Usage:"), "{args:?}: no Usage:");
    Ok(out)
}

fn assert_layout(label: &str, out: &str) {
    assert!(!out.contains('\x1b'), "{label} emitted ANSI when piped");
    for l in out.lines() {
        assert!(
            l.chars().count() <= 80,
            "{label}: {} columns: {l}",
            l.chars().count()
        );
    }
}

#[test]
fn all_help_pages_satisfy_layout_sections_and_clean_state() -> R {
    let env = common::TestEnv::new()?;
    let top = text(&env, &["--help"])?;
    assert_layout("--help", &top);
    for s in SECTIONS {
        assert!(top.lines().any(|l| l == s), "--help: missing {s}");
    }
    for &c in COMMANDS {
        assert!(
            top.lines().any(|l| l.trim_start().starts_with(c)),
            "missing {c}"
        );
    }

    let mut pages = Vec::with_capacity(COMMANDS.len());
    for &c in COMMANDS {
        let out = text(&env, &[c, "--help"])?;
        assert_layout(c, &out);
        assert!(out.contains(&format!("plasma {c}")), "{c} --help");
        assert!(out.contains("Options:"), "{c} --help");
        pages.push((c, out));
    }

    assert_eq!(text(&env, &["-h"])?, top);
    assert_eq!(text(&env, &["help"])?, top);
    assert!(
        !top.lines().any(|l| l.trim_start().starts_with("update")),
        "--help lists update"
    );
    let mcp_help = pages
        .iter()
        .find(|(c, _)| *c == "mcp")
        .map(|(_, s)| s.as_str())
        .ok_or("missing mcp help")?;
    assert_eq!(text(&env, &["help", "mcp"])?, mcp_help);
    for flag in ["--url", "--header", "--command", "--arg", "--env"] {
        assert!(
            mcp_help
                .lines()
                .any(|l| l.split_whitespace().next() == Some(flag)),
            "mcp --help: missing {flag}"
        );
    }
    let run_help = pages
        .iter()
        .find(|(c, _)| *c == "run")
        .map(|(_, s)| s.as_str())
        .ok_or("missing run help")?;
    assert_eq!(text(&env, &["run", "-h"])?, run_help);

    let out = plasma(&env, &["help", "updaet"])?;
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(stderr.contains("unknown help topic `updaet`"), "{stderr}");

    let out = plasma(&env, &["help", "update"])?;
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(stderr.contains("unknown help topic `update`"), "{stderr}");

    let out = plasma(&env, &["update"])?;
    assert!(!out.status.success());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(stderr.contains("unknown argument `update`"), "{stderr}");

    let out = plasma(&env, &["confug", "--help"])?;
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let stderr = String::from_utf8(out.stderr)?;
    assert!(stderr.contains("unknown command `confug`"), "{stderr}");
    assert!(stderr.contains("did you mean `config`?"), "{stderr}");

    assert_eq!(std::fs::read_dir(env.home())?.count(), 0);
    Ok(())
}
